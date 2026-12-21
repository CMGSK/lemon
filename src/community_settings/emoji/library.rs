use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{EmojiPage, RowEdit};
use fluxer_model::GuildEmoji;
use lemon_components::avatar::UserAvatar;
use lemon_components::badge::Badge;
use lemon_components::button::{Button, IconButton};
use lemon_components::card::{Card, SettingRow, card_row};
use lemon_components::control::Tone;
use lemon_components::feedback::{EmptyState, Loading, Note, Notice};
use lemon_components::field::TextField;
use lemon_theme::tokens::{Radius, TextSize, Tokens};

pub(super) fn card(page: &EmojiPage, cx: &mut Context<EmojiPage>) -> AnyElement {
    let query = page.filter.read(cx).value().trim().to_ascii_lowercase();
    let guild = page.guild.read(cx);
    let total = guild.emojis.len();
    let shown: Vec<GuildEmoji> = guild
        .emojis
        .iter()
        .filter(|emoji| query.is_empty() || emoji.name.to_ascii_lowercase().contains(&query))
        .cloned()
        .collect();
    let (error, loading) = (guild.error.clone(), guild.is_loading());

    let head = SettingRow::new(
        format!("{total} emoji"),
        div()
            .w(px(240.))
            .child(TextField::search(&page.filter).label("Filter emoji")),
    );
    let state = if let Some(error) = error {
        let retry = Button::new("emoji-reload", "Retry")
            .small()
            .on_click(cx.listener(|this, _, window, cx| {
                let session = this.session.clone();
                this.guild
                    .update(cx, |guild, cx| guild.reload(session, window, cx));
            }));
        Some(
            card_row()
                .child(Notice::error(error).action(retry))
                .into_any_element(),
        )
    } else if !shown.is_empty() {
        None
    } else if loading && total == 0 {
        Some(Loading::new().label("Loading emoji…").into_any_element())
    } else if total == 0 {
        Some(
            EmptyState::new("No emoji yet. Upload some or import them from 7TV.")
                .into_any_element(),
        )
    } else {
        Some(EmptyState::new("No emoji match your search.").into_any_element())
    };
    Card::new()
        .title("Community emoji")
        .row(head)
        .rows(state)
        .rows(shown.iter().map(|emoji| row(page, emoji, cx)))
        .into_any_element()
}

fn row(page: &EmojiPage, emoji: &GuildEmoji, cx: &mut Context<EmojiPage>) -> AnyElement {
    let t = Tokens::get(cx);
    let media = page.session.media();
    let editing = page.row_edit.as_ref().filter(|edit| edit.id() == emoji.id);
    let busy = page.row_request.is_some();
    let group = SharedString::from(format!("emoji-row-{}", emoji.id));
    let image = div()
        .size(px(40.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(t.radius(Radius::Control))
        .bg(t.well)
        .child(
            img(media.emoji_image(&emoji.id, false, 64))
                .size(px(30.))
                .object_fit(ObjectFit::Contain),
        );

    let editor = |what: AnyElement, act: Button, cx: &Context<EmojiPage>| {
        h_flex()
            .flex_1()
            .min_w_0()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().child(what))
            .child(
                Button::new("emoji-row-cancel", "Cancel")
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_row(cx))),
            )
            .child(act)
            .into_any_element()
    };
    let body = match editing {
        Some(RowEdit::Rename { name, .. }) => {
            let save = Button::new("emoji-rename-save", "Save")
                .primary()
                .busy(busy)
                .on_click(cx.listener(|this, _, window, cx| this.save_rename(window, cx)));
            let input = TextField::new(name).label("Emoji name");
            editor(input.into_any_element(), save, cx)
        }
        Some(RowEdit::Remove { .. }) => {
            let question = div()
                .truncate()
                .text_size(TextSize::Label)
                .text_color(t.ink)
                .child(format!("Remove :{}: for everyone?", emoji.name));
            let remove = Button::new("emoji-remove-confirm", "Remove")
                .icon(IconName::Trash)
                .danger()
                .busy(busy)
                .on_click(cx.listener(|this, _, window, cx| this.confirm_remove(window, cx)));
            editor(question.into_any_element(), remove, cx)
        }
        None => idle(page, emoji, &group, cx),
    };

    v_flex()
        .px(px(18.))
        .py(px(8.))
        .gap(px(4.))
        .child(
            h_flex()
                .id(group.clone())
                .group(group)
                .gap(px(14.))
                .items_center()
                .child(image)
                .child(body),
        )
        .children(
            editing
                .and(page.row_error.clone())
                .map(|error| div().pl(px(54.)).child(Note::error(error))),
        )
        .into_any_element()
}

fn idle(
    page: &EmojiPage,
    emoji: &GuildEmoji,
    group: &SharedString,
    cx: &mut Context<EmojiPage>,
) -> AnyElement {
    let t = Tokens::get(cx);
    let uploader = emoji.user.as_ref().map(|user| {
        let name = user
            .global_name
            .clone()
            .unwrap_or_else(|| user.username.clone());
        let avatar = page
            .session
            .media()
            .avatar(user)
            .map(crate::widgets::avatar_source);
        h_flex()
            .gap(px(6.))
            .items_center()
            .min_w_0()
            .child(UserAvatar::new(name.clone().into(), avatar).size(px(16.)))
            .child(div().truncate().child(name))
    });
    let actions = page.can_edit(emoji).then(|| {
        let (rename, remove) = (emoji.clone(), emoji.clone());
        h_flex()
            .flex_none()
            .gap(px(2.))
            .child(
                IconButton::new(
                    SharedString::from(format!("emoji-rename-{}", emoji.id)),
                    IconName::Pencil,
                    "Rename",
                )
                .reveal_with(group.clone())
                .on_click(
                    cx.listener(move |this, _, window, cx| this.start_rename(&rename, window, cx)),
                ),
            )
            .child(
                IconButton::new(
                    SharedString::from(format!("emoji-remove-{}", emoji.id)),
                    IconName::Trash,
                    "Remove",
                )
                .tone(Tone::Danger)
                .reveal_with(group.clone())
                .on_click(cx.listener(move |this, _, _, cx| this.ask_remove(&remove, cx))),
            )
    });
    h_flex()
        .flex_1()
        .min_w_0()
        .gap(px(14.))
        .items_center()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(1.))
                .child(
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .child(
                            div()
                                .truncate()
                                .text_size(TextSize::Label)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.ink)
                                .child(format!(":{}:", emoji.name)),
                        )
                        .when(emoji.animated, |name| name.child(Badge::new("GIF"))),
                )
                .children(uploader.map(|uploader| {
                    uploader
                        .text_size(TextSize::Caption)
                        .text_color(t.ink_muted)
                })),
        )
        .children(actions)
        .into_any_element()
}
