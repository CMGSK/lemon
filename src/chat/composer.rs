use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Context as _;
use gpui_kit::assets::IconName;
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::input::{
    Enter, Escape, IndentInline, InputEvent, InputGroup, InputGroupAddon, InputGroupAddonAlignment,
    MoveDown, MoveUp, Paste, TextDecoration, Textarea, TextareaState,
};
use gpui_kit::component::{FocusableExt as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::attachment_tray::{Tile, TrayBounds, Well, attachment_tray};
use super::clipboard;
use super::composer_markdown::{self, Look};
use super::draft_attachment::DraftAttachment;
use super::lemon_phrase::wish;
use super::mention::Named;
use super::mention_completion::MentionCompletion;
use super::mention_picker::MentionPicker;
use super::mention_query::{Query, active_query};
use super::mention_target::MentionTarget;
use super::quote_continue::{self, NewLine};
use super::tray_physics::Tray;
use crate::chat::link_rewrite::rewrite;
use crate::runtime::spawn_request;
use crate::settings::AppSettings;
use fluxer_client::AttachmentUpload;
use fluxer_model::{AttachmentLimits, MessageId, PermissionOverwrite, ReplyTo};
use lemon_components::text::EmojiText;
use lemon_theme::controls::button;
use lemon_theme::surface::{Lit, Tip as _, icon_button_sized, lit};
use lemon_theme::tokens::{BAR_HEIGHT, GUTTER, Radius, Tokens};

pub struct Composer {
    input: Entity<TextareaState>,
    attachments: Vec<DraftAttachment>,
    /// Isolated leaf view owning the tray's physics animation so tile motion
    /// doesn't re-render `Composer` (`InputGroup`, `Textarea`, buttons) at
    /// 60–144 FPS.
    tray: Entity<AttachmentTray>,
    /// Whether files from outside are being dragged over the window.
    files_dragged: bool,
    /// Where dropped files that are still loading were let go, in tray space.
    dropped_at: Option<(f32, f32)>,
    limits: AttachmentLimits,
    next_attachment_id: usize,
    adding_attachments: Option<Task<()>>,
    checking_attachments: Option<Task<()>>,
    attachment_error: Option<SharedString>,
    mentions: Option<Mentions>,
    /// The text's length in bytes, to tell typing from deleting.
    typed: usize,
    reply: Option<Replying>,
    window: AnyWindowHandle,
    _input_events: Subscription,
}

/// The message the draft answers.
pub struct Replying {
    pub id: MessageId,
    pub author: SharedString,
    /// Whether its author gets pinged, or `None` when they can't be: it is
    /// their own message, or a webhook sent it.
    pub mention: Option<bool>,
}

pub enum ReplyEvent {
    /// The reply bar was clicked, to show the message it answers.
    Jump(MessageId),
    /// A reply started, ended or was sent.
    Changed,
}

impl EventEmitter<ReplyEvent> for Composer {}

struct AttachmentTray {
    composer: WeakEntity<Composer>,
    tray: Tray,
    /// Removed or sent files, drawn until they finish hopping away.
    leaving: Vec<DraftAttachment>,
    bounds: TrayBounds,
    last_frame: Option<Instant>,
}

impl AttachmentTray {
    fn new(composer: WeakEntity<Composer>, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            for thumbnail in this.leaving.drain(..).filter_map(|file| file.thumbnail) {
                cx.drop_image(thumbnail, None);
            }
        })
        .detach();
        Self {
            composer,
            tray: Tray::new(),
            leaving: Vec::new(),
            bounds: TrayBounds::default(),
            last_frame: None,
        }
    }

    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tray) = self.bounds.get() {
            self.tray.set_width(f32::from(tray.size.width));
        }
        if !self.tray.is_moving() {
            self.last_frame = None;
            return;
        }
        let was_empty = self.tray.is_empty();
        if cx.reduce_motion() {
            for _ in 0..180 {
                if !self.tray.is_moving() {
                    break;
                }
                for id in self.tray.step(1. / 30.) {
                    if let Some(index) = self.leaving.iter().position(|file| file.id == id)
                        && let Some(thumbnail) = self.leaving.remove(index).thumbnail
                    {
                        cx.drop_image(thumbnail, Some(window));
                    }
                }
            }
            self.last_frame = None;
            if !was_empty && self.tray.is_empty() {
                let composer = self.composer.clone();
                cx.defer(move |cx| {
                    let _ = composer.update(cx, |_, cx| cx.notify());
                });
            }
            return;
        }
        let now = Instant::now();
        let dt = self
            .last_frame
            .map_or(0., |last| (now - last).as_secs_f32());
        self.last_frame = Some(now);
        for id in self.tray.step(dt) {
            if let Some(index) = self.leaving.iter().position(|file| file.id == id)
                && let Some(thumbnail) = self.leaving.remove(index).thumbnail
            {
                cx.drop_image(thumbnail, Some(window));
            }
        }
        if self.tray.is_moving() {
            window.request_animation_frame();
        } else {
            self.last_frame = None;
            if !was_empty && self.tray.is_empty() {
                let composer = self.composer.clone();
                cx.defer(move |cx| {
                    let _ = composer.update(cx, |_, cx| cx.notify());
                });
            }
        }
    }
}

impl Render for AttachmentTray {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.advance(window, cx);
        let Some(composer_entity) = self.composer.upgrade() else {
            return Empty.into_any_element();
        };
        let composer = composer_entity.read(cx);
        let disabled = composer.checking_attachments.is_some();
        let composer_weak = self.composer.clone();
        let tiles = self
            .tray
            .poses()
            .filter_map(|pose| {
                let staying = composer.attachments.iter().find(|file| file.id == pose.id);
                let file =
                    staying.or_else(|| self.leaving.iter().find(|file| file.id == pose.id))?;
                let remove = staying.map(|file| {
                    let id = file.id;
                    let label = format!("Remove {}", file.upload.filename);
                    let composer_weak = composer_weak.clone();
                    let btn = button::icon_tile(
                        ("remove-attachment", id),
                        gpui_kit::assets::IconName::Close,
                        cx,
                    )
                    .size(px(22.))
                    .rounded(Tokens::get(cx).radius(Radius::Chip))
                    .tip(file.error.clone().unwrap_or_else(|| label.into()));
                    if disabled {
                        btn.opacity(0.5).into_any_element()
                    } else {
                        btn.on_click(move |_, window, cx| {
                            let _ = composer_weak
                                .update(cx, |this, cx| this.remove_attachment(id, window, cx));
                        })
                        .into_any_element()
                    }
                });
                Some(Tile {
                    pose,
                    preview: file.preview(),
                    failed: file.error.is_some(),
                    remove,
                })
            })
            .collect();
        let well = (composer.files_dragged || composer.dropped_at.is_some()).then(|| Well {
            left: self.tray.next_slot(),
            hint: composer.attachments.is_empty(),
        });
        attachment_tray(tiles, well, self.bounds.clone(), cx).into_any_element()
    }
}

struct Mentions {
    completion: Entity<MentionCompletion>,
    scroll: ScrollHandle,
    _changed: Subscription,
}

impl Mentions {
    fn reveal_selected(&self, cx: &App) {
        self.scroll
            .scroll_to_item(self.completion.read(cx).selected());
    }
}

#[derive(Clone, Copy)]
enum AttachmentPicker {
    Media,
    Files,
}

enum AttachmentSelection {
    Picker(AttachmentPicker),
    Paths(Vec<PathBuf>),
    ClipboardImages(Vec<Image>),
}

enum AttachmentBatch {
    Files {
        paths: Vec<PathBuf>,
        media_only: bool,
    },
    Images(Vec<Image>),
}

#[derive(Clone)]
pub struct Submit {
    pub text: SharedString,
    pub uploads: Vec<AttachmentUpload>,
    /// The users its pills named, so it reads the same while it sends.
    pub mentioned: Vec<Named>,
    pub reply: Option<ReplyTo>,
}

impl EventEmitter<Submit> for Composer {}

pub(super) struct EmojiPickRequested(pub Bounds<Pixels>);

impl EventEmitter<EmojiPickRequested> for Composer {}

/// Text was typed or pasted into the composer.
pub struct Typed;

impl EventEmitter<Typed> for Composer {}

/// The draft said the words that pour Lemon mode in or out, and was sent.
pub struct LemonWish {
    pub lemon: bool,
}

impl EventEmitter<LemonWish> for Composer {}

const MAX_ROWS: usize = 10;
/// The attach plus leads the bar, a size up from the actions at its end.
const ATTACH_ICON: f32 = 22.;
const ACTION_ICON: f32 = 19.;

/// How a draft saying the Lemon mode words looks: dark on lemon yellow, so
/// it reads in every theme.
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
        // The input wants a window, which live events come without.
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, cx| {
                    input.update(cx, |input, cx| {
                        input.set_placeholder(placeholder, window, cx)
                    });
                })
                .ok();
        });
    }

    pub fn set_overwrites(&self, overwrites: Arc<[PermissionOverwrite]>, cx: &mut Context<Self>) {
        if let Some(mentions) = &self.mentions {
            mentions.completion.update(cx, |completion, cx| {
                completion.set_overwrites(overwrites, cx)
            });
        }
    }

    /// Makes the draft answer a message, replacing any reply already set.
    pub fn reply_to(&mut self, replying: Replying, window: &mut Window, cx: &mut Context<Self>) {
        self.set_reply(Some(replying), cx);
        self.focus(window, cx);
    }

    pub fn replying_to(&self) -> Option<&MessageId> {
        self.reply.as_ref().map(|reply| &reply.id)
    }

    /// Drops the reply when it answers `id`, as when that message is deleted.
    pub fn stop_replying_to(&mut self, id: &MessageId, cx: &mut Context<Self>) {
        if self.replying_to() == Some(id) {
            self.set_reply(None, cx);
        }
    }

    fn set_reply(&mut self, reply: Option<Replying>, cx: &mut Context<Self>) {
        self.reply = reply;
        cx.emit(ReplyEvent::Changed);
        cx.notify();
    }

    fn toggle_reply_mention(&mut self, cx: &mut Context<Self>) {
        if let Some(mention) = self.reply.as_mut().and_then(|reply| reply.mention.as_mut()) {
            *mention = !*mention;
            cx.notify();
        }
    }

    /// Escape closes the mention list first, then the reply.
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

    /// Focuses the input and pastes into it, as Paste does inside it.
    pub fn paste(&self, window: &mut Window, cx: &mut App) {
        self.focus(window, cx);
        window.dispatch_action(Paste.boxed_clone(), cx);
    }

    /// Suggests whom to mention while an `@query` is typed.
    pub fn suggest_mentions(
        &mut self,
        completion: Entity<MentionCompletion>,
        cx: &mut Context<Self>,
    ) {
        self.mentions = Some(Mentions {
            _changed: cx.observe(&completion, |_, _, cx| cx.notify()),
            completion,
            scroll: ScrollHandle::new(),
        });
    }

    pub fn has_draft(&self, cx: &App) -> bool {
        !self.attachments.is_empty()
            || self.attachment_task_pending()
            || !self.input.read(cx).value().is_empty()
    }

    pub fn has_mentions(&self) -> bool {
        self.mentions.is_some()
    }

    pub fn set_recent_speakers(&self, speakers: Vec<MentionTarget>, cx: &mut Context<Self>) {
        if let Some(mentions) = &self.mentions {
            mentions.completion.update(cx, |completion, cx| {
                completion.set_recent_speakers(speakers, cx)
            });
        }
    }

    pub fn push_recent_speaker(
        &self,
        speaker: MentionTarget,
        limit: usize,
        cx: &mut Context<Self>,
    ) {
        if let Some(mentions) = &self.mentions {
            mentions.completion.update(cx, |completion, cx| {
                completion.push_recent_speaker(speaker, limit, cx)
            });
        }
    }

    fn find_mention_query(&self, value: &str, cx: &mut Context<Self>) {
        let Some(mentions) = &self.mentions else {
            return;
        };
        let is_open = mentions.completion.read(cx).is_open();
        if !is_open && !value.contains('@') {
            return;
        }
        let input = self.input.read(cx);
        let pills: Vec<_> = input.tokens().iter().map(|pill| pill.range()).collect();
        let query = active_query(value, input.cursor(), &pills);
        let has_query = query.is_some();
        mentions
            .completion
            .update(cx, |completion, cx| completion.query_changed(query, cx));
        if has_query {
            mentions.reveal_selected(cx);
        }
    }

    /// Styles the draft's markdown and links the way they read once sent, or
    /// lights the whole draft up lemon yellow when it says the Lemon mode words.
    fn decorate(&mut self, value: &str, lemon: bool, cx: &mut Context<Self>) {
        let decorations = match wish(value, lemon) {
            Some(_) => vec![TextDecoration::new(0..value.len(), LEMON_WORDS)],
            None => composer_markdown::decorations(value, &Look::new(Tokens::get(cx))),
        };
        self.input
            .update(cx, |input, cx| input.set_decorations(decorations, cx));
    }

    /// The open picker, which takes the keys it handles from the input.
    fn open_mentions(&self, cx: &App) -> Option<&Mentions> {
        self.mentions
            .as_ref()
            .filter(|mentions| mentions.completion.read(cx).is_open())
    }

    fn move_mention_selection(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(mentions) = self.open_mentions(cx) {
            cx.stop_propagation();
            mentions
                .completion
                .update(cx, |completion, cx| completion.move_selection(by, cx));
            mentions.reveal_selected(cx);
        }
    }

    /// Shift+Enter in a quote: carry the quote onto the new line, or end it
    /// on an empty quote line.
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

    fn accept_selected_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mentions) = self.open_mentions(cx) {
            cx.stop_propagation();
            let selected = mentions.completion.read(cx).selected();
            self.accept_mention(selected, window, cx);
        }
    }

    fn dismiss_mentions(&mut self, cx: &mut Context<Self>) {
        if let Some(mentions) = self.open_mentions(cx) {
            cx.stop_propagation();
            mentions
                .completion
                .update(cx, |completion, cx| completion.dismiss(cx));
        }
    }

    fn accept_mention(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mentions) = &self.mentions else {
            return;
        };
        let Some((query, target)) = mentions
            .completion
            .update(cx, |completion, cx| completion.accept(index, cx))
        else {
            return;
        };
        self.input.update(cx, |input, cx| {
            insert_mention(input, query, &target, window, cx)
        });
        self.focus(window, cx);
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.attachment_task_pending() {
            return;
        }
        if let Some(lemon) = wish(&self.input.read(cx).value(), AppSettings::get(cx).lemon) {
            cx.emit(LemonWish { lemon });
            self.input
                .update(cx, |input, cx| input.set_value("", window, cx));
            return;
        }
        if self.attachments.is_empty() {
            if !self.input.read(cx).value().trim().is_empty() {
                self.submit_draft(window, cx);
            }
            return;
        }

        let uploads: Vec<_> = self
            .attachments
            .iter()
            .map(|file| file.upload.clone())
            .collect();
        self.attachment_error = None;
        self.checking_attachments = Some(spawn_request(
            window,
            cx,
            async move {
                Ok(futures::future::join_all(
                    uploads
                        .iter()
                        .map(|upload| async move { upload.validate_for_upload().await.err() }),
                )
                .await)
            },
            |this, result, window, cx| {
                this.checking_attachments = None;
                match result {
                    Ok(errors) => {
                        for (file, error) in this.attachments.iter_mut().zip(errors) {
                            file.error = error.map(|error| error.to_string().into());
                        }
                        this.attachment_error =
                            this.attachments.iter().find_map(|file| file.error.clone());
                        if this.attachment_error.is_none() {
                            this.submit_draft(window, cx);
                        }
                    }
                    Err(error) => this.attachment_error = Some(error.to_string().into()),
                }
                cx.notify();
            },
        ));
        cx.notify();
    }

    fn submit_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        let value = input.value();
        let mentioned = input
            .tokens()
            .iter()
            .filter_map(|pill| Named::pill(pill.token().text(), pill.token().label()))
            .collect();
        // Files go in the order they sit on the tray, then fly off it.
        {
            let tray = &self.tray.read(cx).tray;
            self.attachments.sort_by_key(|file| tray.slot(file.id));
        }
        let uploads = self
            .attachments
            .iter()
            .map(|file| file.upload.clone())
            .collect();
        let leaving = std::mem::take(&mut self.attachments);
        self.tray.update(cx, |tray, cx| {
            tray.leaving.extend(leaving);
            tray.tray.throw_all();
            cx.notify();
        });
        let reply = self.reply.take().map(|reply| ReplyTo {
            message: reply.id,
            mention: reply.mention.unwrap_or(false),
        });
        if reply.is_some() {
            cx.emit(ReplyEvent::Changed);
        }
        cx.emit(Submit {
            text: rewrite(value.trim(), &AppSettings::get(cx).links).into(),
            uploads,
            mentioned,
            reply,
        });
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.attachment_error = None;
        cx.notify();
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

    fn picker_button(&self, picker: AttachmentPicker, cx: &mut Context<Self>) -> Stateful<Div> {
        let icon = match picker {
            AttachmentPicker::Media => gpui_kit::assets::IconName::Image,
            AttachmentPicker::Files => gpui_kit::assets::IconName::Plus,
        };
        let size = match picker {
            AttachmentPicker::Media => ACTION_ICON,
            AttachmentPicker::Files => ATTACH_ICON,
        };
        icon_button_sized(picker.id(), icon, size, cx)
            .tip(picker.label())
            .when(self.attachment_task_pending(), |button| button.opacity(0.4))
            .on_click(cx.listener(move |this, _, window, cx| {
                if !this.attachment_task_pending() {
                    this.add_attachments(AttachmentSelection::Picker(picker), window, cx);
                }
            }))
    }

    fn attachment_task_pending(&self) -> bool {
        self.adding_attachments.is_some() || self.checking_attachments.is_some()
    }

    fn paste_attachments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input.read(cx).focus_handle(cx).is_focused(window)
            || self.checking_attachments.is_some()
        {
            return;
        }

        if let Some(paths) = clipboard::copied_paths() {
            cx.stop_propagation();
            if !paths.is_empty() {
                self.add_attachments(AttachmentSelection::Paths(paths), window, cx);
            }
            return;
        }

        let Some(clipboard) = cx.read_from_clipboard() else {
            return;
        };
        let images: Vec<_> = clipboard
            .entries
            .into_iter()
            .filter_map(|entry| match entry {
                ClipboardEntry::Image(image) => Some(image),
                _ => None,
            })
            .collect();
        if !images.is_empty() {
            cx.stop_propagation();
            self.add_attachments(AttachmentSelection::ClipboardImages(images), window, cx);
        }
    }

    fn add_attachments(
        &mut self,
        selection: AttachmentSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.attachment_task_pending() {
            return;
        }
        let staged = self.attachments.len();
        let limits = self.limits;
        let executor = cx.background_executor().clone();
        let first_id = self.next_attachment_id;
        self.attachment_error = None;
        let restore_focus = !matches!(selection, AttachmentSelection::ClipboardImages(_));
        self.adding_attachments = Some(cx.spawn_in(window, async move |view, cx| {
            let result = async move {
                let batch = selection.read(staged, limits.max_count).await?;
                executor
                    .spawn(async move { batch.load(first_id, limits.max_file_size) })
                    .await
            }
            .await;
            view.update_in(cx, |this, window, cx| {
                this.adding_attachments = None;
                match result {
                    Ok(attachments) => {
                        this.next_attachment_id += attachments.len();
                        this.land(&attachments, cx);
                        this.attachments.extend(attachments);
                    }
                    Err(error) => {
                        this.dropped_at = None;
                        this.attachment_error = Some(format!("{error:#}").into());
                    }
                }
                if restore_focus {
                    this.focus(window, cx);
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// Stages files dropped on the chat; they fall from where they were let go.
    pub fn drop_files(
        &mut self,
        paths: Vec<PathBuf>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files_dragged = false;
        if !paths.is_empty() && !self.attachment_task_pending() {
            // Measured now: an empty tray closes once the drag ends.
            self.dropped_at = self.tray.read(cx).bounds.get().map(|tray| {
                (
                    f32::from(at.x - tray.left()),
                    f32::from(at.y - tray.bottom()),
                )
            });
            self.add_attachments(AttachmentSelection::Paths(paths), window, cx);
        }
        cx.notify();
    }

    /// Puts new tiles on the tray: from the drop point when there was one,
    /// else straight down into the next slots.
    fn land(&mut self, files: &[DraftAttachment], cx: &mut Context<Self>) {
        let dropped_at = self.dropped_at.take();
        self.tray.update(cx, |tray, cx| {
            for file in files {
                match dropped_at {
                    Some((x, y)) => tray.tray.drop_at(file.id, x, y),
                    None => tray.tray.drop_in(file.id),
                }
            }
            cx.notify();
        });
    }

    fn remove_attachment(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.checking_attachments.is_some() {
            return;
        }
        if let Some(index) = self.attachments.iter().position(|file| file.id == id) {
            let removed = self.attachments.remove(index);
            self.tray.update(cx, |tray, cx| {
                tray.leaving.push(removed);
                tray.tray.remove(id);
                cx.notify();
            });
            self.attachment_error = None;
            self.focus(window, cx);
            cx.notify();
        }
    }

    /// Fluxer's reply bar: who the draft answers, whether they get pinged,
    /// and a way out. It caps the composer card, a hairline above the text.
    fn render_reply(
        &self,
        reply: &Replying,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (ink, ink_muted, accent, hairline, bar) =
            (t.ink, t.ink_muted, t.accent_text, t.hairline, t.bar());
        let (card_r, control_r) = (
            t.radius_within(Radius::Sheet, GUTTER),
            t.radius(Radius::Control),
        );
        let id = reply.id;
        let target = h_flex()
            .id("reply-target")
            .flex_1()
            .min_w_0()
            .gap_1()
            .cursor_pointer()
            .child("Replying to")
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink)
                    .child(EmojiText::new(reply.author.clone())),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(ReplyEvent::Jump(id))));
        let mention = reply.mention.map(|on| {
            // Lit in the accent while on, as other switched-on buttons are.
            let Lit {
                fill,
                hover_fill,
                text,
                hover_text,
            } = lit("reply-mention", on, accent, transparent_black(), window, cx);
            let (label, tip) = match on {
                true => (
                    "ON",
                    "Click to disable pinging the user you're replying to.",
                ),
                false => (
                    "OFF",
                    "Click to enable pinging the user you're replying to.",
                ),
            };
            h_flex()
                .id("reply-mention")
                .flex_none()
                .gap_1()
                .h(px(24.))
                .px(px(8.))
                .rounded(control_r)
                .cursor_pointer()
                .bg(fill)
                .text_color(text)
                .hover(move |s| s.bg(hover_fill).text_color(hover_text))
                .child(Icon::new(IconName::AtSign).size(px(14.)))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
                .tip(tip)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_reply_mention(cx)))
        });
        h_flex()
            .gap_2()
            .pl(px(14.))
            .pr(px(6.))
            .py(px(4.))
            .text_size(px(13.))
            .text_color(ink_muted)
            .rounded_t(card_r)
            .bg(bar)
            .border_b_1()
            .border_color(hairline)
            .child(target)
            .children(mention)
            .child(
                icon_button_sized("cancel-reply", IconName::Close, 14., cx)
                    .tip("Cancel reply")
                    .on_click(cx.listener(|this, _, _, cx| this.set_reply(None, cx))),
            )
    }

    fn render_attachments(&self) -> InputGroupAddon {
        InputGroupAddon::new("composer-attachments")
            .align(InputGroupAddonAlignment::BlockStart)
            .child(self.tray.clone())
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.files_dragged = false;
        }
        let tray_empty = self.tray.read(cx).tray.is_empty();
        let show_tray = self.files_dragged || self.dropped_at.is_some() || !tray_empty;
        if !show_tray {
            self.tray.read(cx).bounds.set(None);
        }
        let t = Tokens::get(cx);
        // A filled field inside the sheet, so no frame or lift of its own.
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
        let emoji_bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let measure_emoji = emoji_bounds.clone();
        let input = InputGroup::new("composer-input")
            .large()
            .rounded(card_r)
            .when(self.reply.is_some(), |input| input.rounded_t_none())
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
                        icon_button_sized(
                            "pick-message-emoji",
                            IconName::FaceSlightlySmiling,
                            ACTION_ICON,
                            cx,
                        )
                        .tip("Insert emoji")
                        .on_prepaint(move |bounds, _, _| measure_emoji.set(bounds))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(EmojiPickRequested(emoji_bounds.get()))
                        })),
                    )
                    .child(
                        icon_button_sized(
                            "mention",
                            gpui_kit::assets::IconName::AtSign,
                            ACTION_ICON,
                            cx,
                        )
                        .tip("Mention someone")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.input
                                .update(cx, |input, cx| input.insert("@", window, cx));
                            this.focus(window, cx);
                        })),
                    ),
            )
            .when(show_tray, |input| input.addon(self.render_attachments()));
        let picker = self.open_mentions(cx).map(|mentions| {
            let completion = mentions.completion.read(cx);
            let view = cx.entity().downgrade();
            MentionPicker::new(
                completion.suggestions().to_vec(),
                completion.selected(),
                mentions.scroll.clone(),
                move |index, window, cx| {
                    view.update(cx, |this, cx| this.accept_mention(index, window, cx))
                        .ok();
                },
            )
        });
        let input = div()
            .relative()
            // GPUI leaves focus where it was when a click lands on something
            // that can't take it, so let go of it ourselves. A click on the
            // mention picker lands outside too, and accepting refocuses.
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
                this.accept_selected_mention(window, cx)
            }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| this.escape(cx)))
            .child(input)
            .children(picker);
        v_flex()
            .w_full()
            .px(px(GUTTER))
            .pb(px(GUTTER))
            .gap_1()
            .on_drag_move(
                cx.listener(|this, _: &DragMoveEvent<ExternalPaths>, _, cx| {
                    if !std::mem::replace(&mut this.files_dragged, true) {
                        cx.notify();
                    }
                }),
            )
            .child(
                v_flex()
                    .children(
                        self.reply
                            .as_ref()
                            .map(|reply| self.render_reply(reply, window, cx)),
                    )
                    .child(input),
            )
            .when_some(self.attachment_error.clone(), |this, error| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(Tokens::get(cx).danger)
                        .child(error),
                )
            })
    }
}

/// Replaces the `@query` with the mention and a space to type on after.
fn insert_mention(
    input: &mut TextareaState,
    query: Query,
    target: &MentionTarget,
    window: &mut Window,
    cx: &mut Context<TextareaState>,
) {
    match target.inline_token() {
        Some(token) => {
            let end = query.range.start + token.text().len();
            if input
                .replace_range_with_token(query.range, token, window, cx)
                .is_err()
            {
                return;
            }
            input.set_selected_range(end..end, cx);
        }
        None => {
            input.set_selected_range(query.range, cx);
            input.replace(target.wire(), window, cx);
        }
    }
    input.insert(" ", window, cx);
}

impl AttachmentPicker {
    fn id(self) -> &'static str {
        match self {
            Self::Media => "attach-media",
            Self::Files => "attach-files",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Media => "Attach media",
            Self::Files => "Attach files",
        }
    }

    #[cfg(target_os = "linux")]
    async fn select(self, staged: usize, max_count: usize) -> anyhow::Result<Vec<PathBuf>> {
        use ashpd::desktop::file_chooser::{FileFilter, OpenFileRequest};

        let remaining = max_count.saturating_sub(staged);
        check_attachment_count(1, remaining, max_count)?;

        let mut request = OpenFileRequest::default()
            .title("Open File")
            .accept_label(self.label())
            .modal(true)
            .multiple(true);
        if matches!(self, Self::Media) {
            request = request.filter(
                FileFilter::new("Media")
                    .mimetype("image/*")
                    .mimetype("video/*"),
            );
        }
        let request = request
            .send()
            .await
            .context("Couldn't open the file picker")?;
        let selection = match request.response() {
            Ok(selection) => selection,
            // GPUI also treats an unsuccessful portal response as dismissal.
            Err(ashpd::Error::Response(_)) => return Ok(Vec::new()),
            Err(error) => return Err(error).context("Couldn't select files"),
        };
        let paths: Vec<_> = selection
            .uris()
            .iter()
            .filter_map(|uri| reqwest::Url::parse(uri.as_str()).ok()?.to_file_path().ok())
            .collect();
        check_attachment_count(paths.len(), remaining, max_count)?;
        Ok(paths)
    }

    #[cfg(not(target_os = "linux"))]
    async fn select(self, _staged: usize, _max_count: usize) -> anyhow::Result<Vec<PathBuf>> {
        Err(anyhow::anyhow!(
            "File picker is not supported on this platform."
        ))
    }
}

impl AttachmentSelection {
    async fn read(self, staged: usize, max_count: usize) -> anyhow::Result<AttachmentBatch> {
        let remaining = max_count.saturating_sub(staged);
        match self {
            Self::Picker(picker) => Ok(AttachmentBatch::Files {
                paths: picker.select(staged, max_count).await?,
                media_only: matches!(picker, AttachmentPicker::Media),
            }),
            Self::Paths(paths) => {
                check_attachment_count(paths.len(), remaining, max_count)?;
                Ok(AttachmentBatch::Files {
                    paths,
                    media_only: false,
                })
            }
            Self::ClipboardImages(images) => {
                check_attachment_count(images.len(), remaining, max_count)?;
                Ok(AttachmentBatch::Images(images))
            }
        }
    }
}

impl AttachmentBatch {
    fn load(self, first_id: usize, max_file_size: u64) -> anyhow::Result<Vec<DraftAttachment>> {
        match self {
            Self::Files { paths, media_only } => paths
                .iter()
                .enumerate()
                .map(|(index, path)| {
                    let file = DraftAttachment::load(first_id + index, path, max_file_size)?;
                    // Picker filters are advisory.
                    anyhow::ensure!(
                        !media_only
                            || file.thumbnail.is_some()
                            || file.upload.content_type.starts_with("image/")
                            || file.upload.content_type.starts_with("video/"),
                        "{} is not media",
                        file.upload.filename
                    );
                    Ok(file)
                })
                .collect(),
            Self::Images(images) => images
                .into_iter()
                .enumerate()
                .map(|(index, image)| {
                    DraftAttachment::from_image(first_id + index, image, max_file_size)
                })
                .collect(),
        }
    }
}

fn check_attachment_count(count: usize, remaining: usize, max_count: usize) -> anyhow::Result<()> {
    anyhow::ensure!(
        count <= remaining,
        "You can attach up to {max_count} files per message."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Image, ImageFormat};

    use super::{
        AttachmentLimits, AttachmentPicker, AttachmentSelection, Composer, Context,
        DraftAttachment, Window,
    };
    use std::path::Path;

    impl Composer {
        pub(in crate::chat) fn submit_for_test(
            &mut self,
            text: &str,
            path: Option<&Path>,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> anyhow::Result<()> {
            if let Some(path) = path {
                self.attachments.push(DraftAttachment::load(
                    self.next_attachment_id,
                    path,
                    self.limits.max_file_size,
                )?);
                let id = self.next_attachment_id;
                self.tray.update(cx, |tray, cx| {
                    tray.tray.drop_in(id);
                    cx.notify();
                });
                self.next_attachment_id += 1;
            }
            self.input.update(cx, |input, cx| {
                input.set_value(text.to_owned(), window, cx);
            });
            self.submit(window, cx);
            Ok(())
        }
    }

    #[test]
    fn both_pickers_enforce_the_instance_count_limit_before_opening() {
        for picker in [AttachmentPicker::Media, AttachmentPicker::Files] {
            let error = futures::executor::block_on(picker.select(3, 3)).unwrap_err();
            assert_eq!(
                error.to_string(),
                "You can attach up to 3 files per message."
            );
        }
    }

    #[test]
    fn stages_copied_non_image_files_without_decoding_them() {
        let directory = tempfile::tempdir().unwrap();
        let files: [(&str, &[u8], &str); 4] = [
            ("notes.txt", b"some notes", "text/plain"),
            ("document.pdf", b"%PDF-1.7", "application/pdf"),
            ("payload.bin", b"\x00\xff", "application/octet-stream"),
            ("README", b"no extension", "application/octet-stream"),
        ];
        let paths: Vec<_> = files
            .iter()
            .map(|(name, bytes, _)| {
                let path = directory.path().join(name);
                std::fs::write(&path, bytes).unwrap();
                path
            })
            .collect();
        let too_many = AttachmentSelection::Paths(paths.clone());
        assert!(futures::executor::block_on(too_many.read(1, paths.len())).is_err());
        let selection = AttachmentSelection::Paths(paths);
        let batch = futures::executor::block_on(selection.read(0, files.len())).unwrap();
        let attachments = batch
            .load(0, AttachmentLimits::default().max_file_size)
            .unwrap();
        assert_eq!(attachments.len(), files.len());
        for (attachment, (name, bytes, content_type)) in attachments.iter().zip(files) {
            assert!(attachment.thumbnail.is_none());
            assert_eq!(attachment.upload.filename, name);
            assert_eq!(attachment.upload.content_type, content_type);
            assert_eq!(attachment.upload.size(), bytes.len() as u64);
        }
    }

    #[test]
    fn stages_a_fileless_clipboard_image_with_a_thumbnail_and_upload_metadata() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let bytes = png.into_inner();
        let size = bytes.len() as u64;
        let image = Image {
            format: ImageFormat::Png,
            bytes,
            id: 0,
        };
        assert!(DraftAttachment::from_image(0, image.clone(), size - 1).is_err());
        let selection = AttachmentSelection::ClipboardImages(vec![image]);
        let batch = futures::executor::block_on(selection.read(1, 2)).unwrap();
        let attachments = batch.load(0, size).unwrap();
        let attachment = &attachments[0];
        assert!(attachment.thumbnail.is_some());
        assert_eq!(attachment.upload.filename, "clipboard.png");
        assert_eq!(attachment.upload.content_type, "image/png");
        assert_eq!(attachment.upload.size(), size);
    }
}

#[cfg(test)]
mod quote_tests {
    use gpui_kit::base::Root;
    use gpui_kit::{AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext};

    use super::Composer;
    use crate::settings::AppSettings;
    use fluxer_model::AttachmentLimits;

    fn composer(cx: &mut TestAppContext) -> (Entity<Composer>, &mut VisualTestContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            AppSettings::default().install(cx);
        });
        let mut composer = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view =
                cx.new(|cx| Composer::new("Message", AttachmentLimits::default(), window, cx));
            composer = Some(view.clone());
            Root::new(view, window, cx)
        });
        let composer = composer.unwrap();
        cx.update(|window, cx| {
            let composer = composer.clone();
            composer.update(cx, |composer, cx| composer.focus(window, cx));
            window.draw(cx).clear(cx);
        });
        (composer, cx)
    }

    fn draft(composer: &Entity<Composer>, cx: &mut VisualTestContext) -> String {
        cx.update(|_, cx| composer.read(cx).input.read(cx).value().to_string())
    }

    #[gpui_kit::test]
    fn shift_enter_carries_a_quote_and_ends_it_on_an_empty_line(cx: &mut TestAppContext) {
        let (composer, cx) = composer(cx);
        cx.simulate_input("> hi");
        cx.simulate_keystrokes("shift-enter");
        assert_eq!(draft(&composer, cx), "> hi\n> ");
        cx.simulate_keystrokes("shift-enter");
        assert_eq!(draft(&composer, cx), "> hi\n");
        cx.simulate_input("plain");
        cx.simulate_keystrokes("shift-enter");
        assert_eq!(draft(&composer, cx), "> hi\nplain\n");
    }

    #[gpui_kit::test]
    fn paste_without_focus_focuses_the_input_and_pastes(cx: &mut TestAppContext) {
        let (composer, cx) = composer(cx);
        cx.update(|window, cx| {
            window.blur(cx);
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("hello".into()));
            let composer = composer.clone();
            composer.update(cx, |composer, cx| composer.paste(window, cx));
        });
        cx.run_until_parked();
        assert_eq!(draft(&composer, cx), "hello");
        cx.update(|window, cx| {
            let focused = composer.read(cx).input.read(cx).focus_handle(cx);
            assert!(focused.is_focused(window));
        });
    }
}
