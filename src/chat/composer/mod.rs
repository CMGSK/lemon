mod attachments;
mod mentions;
mod reply;
mod submit;
#[cfg(test)]
mod tests;
mod tray;

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::input::{
    Enter, Escape, IndentInline, InputEvent, InputGroup, InputGroupAddon, InputGroupAddonAlignment,
    MoveDown, MoveUp, Paste, TextDecoration, Textarea, TextareaState,
};
use gpui_kit::component::{FocusableExt as _, Sizable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use self::attachments::AttachmentPicker;
use self::mentions::Mentions;
use self::reply::REPLY_ROOM;
pub use self::reply::{ReplyEvent, Replying};
use self::tray::AttachmentTray;
use super::composer_markdown::{self, Look};
use super::draft_attachment::DraftAttachment;
use super::lemon_phrase::wish;
use super::mention::Named;
use super::mention_picker::MentionPicker;
use super::quote_continue::{self, NewLine};
use crate::settings::AppSettings;
use fluxer_client::AttachmentUpload;
use fluxer_model::{AttachmentLimits, PermissionOverwrite, ReplyTo};
use lemon_components::button::IconButton;
use lemon_components::feedback::Note;
use lemon_components::reveal::reveal;
use lemon_theme::motion;
use lemon_theme::tokens::{BAR_HEIGHT, GUTTER, Radius, Tokens};

const ERROR_ROOM: Pixels = px(28.);

pub struct Composer {
    input: Entity<TextareaState>,
    attachments: Vec<DraftAttachment>,
    tray: Entity<AttachmentTray>,
    files_dragged: bool,
    dropped_at: Option<(f32, f32)>,
    limits: AttachmentLimits,
    next_attachment_id: usize,
    adding_attachments: Option<Task<()>>,
    checking_attachments: Option<Task<()>>,
    attachment_error: Option<SharedString>,
    mentions: Option<Mentions>,
    typed: usize,
    reply: Option<Replying>,
    window: AnyWindowHandle,
    _input_events: Subscription,
}

impl EventEmitter<ReplyEvent> for Composer {}

#[derive(Clone)]
pub struct Submit {
    pub text: SharedString,
    pub uploads: Vec<AttachmentUpload>,
    pub mentioned: Vec<Named>,
    pub reply: Option<ReplyTo>,
}

impl EventEmitter<Submit> for Composer {}

pub(super) struct EmojiPickRequested(pub Bounds<Pixels>);

impl EventEmitter<EmojiPickRequested> for Composer {}

pub struct Typed;

impl EventEmitter<Typed> for Composer {}

pub struct LemonWish {
    pub lemon: bool,
}

impl EventEmitter<LemonWish> for Composer {}

const MAX_ROWS: usize = 10;

const LEMON_WORDS: HighlightStyle = HighlightStyle {
    color: Some(Hsla {
        h: 0.13,
        s: 1.,
        l: 0.12,
        a: 1.,
    }),
    font_weight: Some(FontWeight::BOLD),
    font_style: None,
    background_color: Some(Hsla {
        h: 0.14,
        s: 1.,
        l: 0.6,
        a: 1.,
    }),
    underline: None,
    strikethrough: None,
    fade_out: None,
};

impl Composer {
    pub fn new(
        placeholder: impl Into<SharedString>,
        limits: AttachmentLimits,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, MAX_ROWS)
                .submit_on_enter(true)
                .placeholder(placeholder)
        });
        let input_events = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { shift: false, .. } => this.submit(window, cx),
                InputEvent::Change => {
                    let value = this.input.read(cx).value();
                    let typed = value.len();
                    let lemon = AppSettings::get(cx).lemon;
                    if std::mem::replace(&mut this.typed, typed) < typed && lemon {
                        cx.emit(Typed);
                    }
                    if this.attachment_error.take().is_some() {
                        cx.notify();
                    }
                    this.find_mention_query(&value, cx);
                    this.decorate(&value, lemon, cx);
                }
                _ => {}
            },
        );
        let tray = cx.new({
            let composer = cx.weak_entity();
            move |cx| AttachmentTray::new(composer, cx)
        });
        cx.on_release(|this, cx| {
            for thumbnail in this.attachments.drain(..).filter_map(|file| file.thumbnail) {
                cx.drop_image(thumbnail, None);
            }
        })
        .detach();
        Self {
            input,
            attachments: Vec::new(),
            tray,
            files_dragged: false,
            dropped_at: None,
            limits,
            next_attachment_id: 0,
            adding_attachments: None,
            checking_attachments: None,
            attachment_error: None,
            mentions: None,
            typed: 0,
            reply: None,
            window: window.window_handle(),
            _input_events: input_events,
        }
    }

    pub fn set_placeholder(&self, placeholder: String, cx: &mut Context<Self>) {
        let (input, window) = (self.input.clone(), self.window);
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, cx| {
                    input.update(cx, |input, cx| {
                        input.set_placeholder(placeholder, window, cx);
                    });
                })
                .ok();
        });
    }

    pub fn set_overwrites(&self, overwrites: Arc<[PermissionOverwrite]>, cx: &mut Context<Self>) {
        if let Some(mentions) = &self.mentions {
            mentions.completion.update(cx, |completion, cx| {
                completion.set_overwrites(overwrites, cx);
            });
        }
    }

    fn escape(&mut self, cx: &mut Context<Self>) {
        if self.open_mentions(cx).is_some() {
            self.dismiss_mentions(cx);
        } else if self.reply.is_some() {
            cx.stop_propagation();
            self.set_reply(None, cx);
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    pub fn paste(&self, window: &mut Window, cx: &mut App) {
        self.focus(window, cx);
        window.dispatch_action(Paste.boxed_clone(), cx);
    }

    pub fn has_draft(&self, cx: &App) -> bool {
        !self.attachments.is_empty()
            || self.attachment_task_pending()
            || !self.input.read(cx).value().is_empty()
    }

    fn decorate(&mut self, value: &str, lemon: bool, cx: &mut Context<Self>) {
        let decorations = match wish(value, lemon) {
            Some(_) => vec![TextDecoration::new(0..value.len(), LEMON_WORDS)],
            None => composer_markdown::decorations(value, &Look::new(Tokens::get(cx))),
        };
        self.input
            .update(cx, |input, cx| input.set_decorations(decorations, cx));
    }

    fn continue_quote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        let range = input.selected_range();
        if !range.is_empty() {
            return;
        }
        let Some(edit) = quote_continue::new_line(&input.value(), range.start) else {
            return;
        };
        cx.stop_propagation();
        self.input.update(cx, |input, cx| match edit {
            NewLine::Insert(text) => input.insert(text, window, cx),
            NewLine::EndQuote(marker) => {
                input.set_selected_range(marker, cx);
                input.replace("", window, cx);
            }
        });
    }

    pub(super) fn insert_emoji(
        &mut self,
        emoji: fluxer_model::ReactionEmoji,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.checking_attachments.is_some() {
            return;
        }
        let text = match emoji.id {
            Some(id) => {
                let marker = if emoji.animated { "a" } else { "" };
                format!("<{marker}:{}:{id}>", emoji.name)
            }
            None => emoji.name,
        };
        self.input
            .update(cx, |input, cx| input.insert(&text, window, cx));
        self.focus(window, cx);
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reply = motion::linger(
            "composer-reply",
            self.reply.clone(),
            motion::STANDARD,
            window,
            cx,
        );
        let error = motion::linger(
            "composer-error",
            self.attachment_error.clone(),
            motion::STANDARD,
            window,
            cx,
        );
        let suggestions = self.open_mentions(cx).map(|mentions| {
            let completion = mentions.completion.read(cx);
            let suggestions: Rc<[_]> = completion.suggestions().into();
            (suggestions, completion.selected(), mentions.scroll.clone())
        });
        let mentions = motion::linger("composer-mentions", suggestions, motion::QUICK, window, cx);
        if !cx.has_active_drag() {
            self.files_dragged = false;
        }
        let tray_empty = self.tray.read(cx).tray.is_empty();
        let show_tray = self.files_dragged || self.dropped_at.is_some() || !tray_empty;
        if !show_tray {
            self.tray.read(cx).bounds.set(None);
        }
        let t = Tokens::get(cx);
        let mut shadow = Vec::new();
        if self.files_dragged {
            shadow.push(BoxShadow {
                color: t.accent.opacity(0.55),
                offset: point(px(0.), px(0.)),
                blur_radius: px(18.),
                spread_radius: px(1.),
                inset: false,
            });
        }
        let bar = t.bar();
        let card_r = t.radius_within(Radius::Sheet, GUTTER);
        let emoji_bounds = Rc::new(std::cell::Cell::new(Bounds::default()));
        let measure_emoji = emoji_bounds.clone();
        let input = InputGroup::new("composer-input")
            .large()
            .rounded(card_r)
            .when_some(reply.as_ref(), |input, reply| {
                input.rounded_t(card_r * (1. - reply.amount))
            })
            .border_0()
            .focus_ring(false)
            .min_h(px(BAR_HEIGHT))
            .justify_center()
            .px(px(12.))
            .py(px(6.))
            .bg(bar)
            .shadow(shadow)
            .readonly(self.checking_attachments.is_some())
            .input(Textarea::new(&self.input).min_h_0())
            .addon(
                InputGroupAddon::new("composer-attach")
                    .align(InputGroupAddonAlignment::InlineStart)
                    .child(self.picker_button(AttachmentPicker::Files, cx)),
            )
            .addon(
                InputGroupAddon::new("composer-actions")
                    .align(InputGroupAddonAlignment::InlineEnd)
                    .child(self.picker_button(AttachmentPicker::Media, cx))
                    .child(
                        div()
                            .on_prepaint(move |bounds, _, _| measure_emoji.set(bounds))
                            .child(
                                IconButton::new(
                                    "pick-message-emoji",
                                    IconName::FaceSlightlySmiling,
                                    "Insert emoji",
                                )
                                .on_click(cx.listener(
                                    move |_, _, _, cx| {
                                        cx.emit(EmojiPickRequested(emoji_bounds.get()));
                                    },
                                )),
                            ),
                    )
                    .child(
                        IconButton::new("mention", IconName::AtSign, "Mention someone").on_click(
                            cx.listener(|this, _, window, cx| {
                                this.input
                                    .update(cx, |input, cx| input.insert("@", window, cx));
                                this.focus(window, cx);
                            }),
                        ),
                    ),
            )
            .when(show_tray, |input| input.addon(self.render_attachments()));
        let picker = mentions.map(|mentions| {
            let (suggestions, selected, scroll) = mentions.value.clone();
            let view = cx.entity().downgrade();
            MentionPicker::new(suggestions, selected, scroll, move |index, window, cx| {
                view.update(cx, |this, cx| this.accept_mention(index, window, cx))
                    .ok();
            })
            .shown(mentions.amount, mentions.leaving)
        });
        let input = div()
            .relative()
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                if this.input.read(cx).focus_handle(cx).is_focused(window) {
                    window.blur(cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Paste, window, cx| {
                this.paste_attachments(window, cx);
            }))
            .capture_action(
                cx.listener(|this, _: &MoveUp, _, cx| this.move_mention_selection(-1, cx)),
            )
            .capture_action(
                cx.listener(|this, _: &MoveDown, _, cx| this.move_mention_selection(1, cx)),
            )
            .capture_action(cx.listener(|this, enter: &Enter, window, cx| {
                match (enter.secondary, enter.shift) {
                    (false, false) => this.accept_selected_mention(window, cx),
                    (false, true) => this.continue_quote(window, cx),
                    _ => {}
                }
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                this.accept_selected_mention(window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| this.escape(cx)))
            .child(input)
            .children(picker);
        v_flex()
            .w_full()
            .px(px(GUTTER))
            .pb(px(GUTTER))
            .on_drag_move(
                cx.listener(|this, _: &DragMoveEvent<ExternalPaths>, _, cx| {
                    if !std::mem::replace(&mut this.files_dragged, true) {
                        cx.notify();
                    }
                }),
            )
            .child(
                v_flex()
                    .children(reply.map(|reply| {
                        let bar = self.render_reply(&reply.value, cx);
                        reveal(REPLY_ROOM, reply.amount, bar)
                            .debug_selector(|| "composer-reply".into())
                    }))
                    .child(input),
            )
            .children(error.map(|error| {
                let note = div().pt(px(4.)).child(Note::error(error.value));
                reveal(ERROR_ROOM, error.amount, note)
            }))
    }
}
