//! The community's emoji: find one, rename it, or remove it.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{EmojiPage, RowEdit};
use crate::components::settings_overlay::layout::{field, section};
use fluxer_model::GuildEmoji;
use lemon_components::user_avatar::UserAvatar;
use lemon_theme::controls::button;
use lemon_theme::surface::{Tip as _, icon_button};
use lemon_theme::tokens::{Radius, Tokens};

pub(super) fn card(page: &EmojiPage, cx: &mut Context<EmojiPage>) -> AnyElement {
    let t = Tokens::get(cx);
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

    let head = h_flex()
        .px(px(18.))
        .py(px(12.))
        .gap(px(12.))
        .items_center()
        .child(
            div()
                .flex_1()
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.ink)
                .child(format!("{total} emoji")),
        )
        .child(
            field(cx)
                .child(
                    Icon::new(IconName::Search)
                        .size(px(13.))
                        .text_color(t.ink_faint)
                        .ml(px(6.))
                        .flex_none(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&page.filter).appearance(false).small()),
                ),
        );

    let mut rows = vec![head.into_any_element()];
    if let Some(error) = error {
        rows.push(
            h_flex()
                .px(px(18.))
                .py(px(14.))
                .gap(px(12.))
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .text_size(px(13.))
                        .text_color(t.danger)
                        .child(error),
                )
                .child(
                    button::raised("emoji-reload", "Retry", cx).on_click(cx.listener(
                        |this, _, window, cx| {
                            let session = this.session.clone();
                            this.guild
                                .update(cx, |guild, cx| guild.reload(session, window, cx));
                        },
                    )),
                )
                .into_any_element(),
        );
    } else if shown.is_empty() {
        let status = if loading && total == 0 {
            "Loading emoji…"
        } else if total == 0 {
            "No emoji yet. Upload some or import them from 7TV."
        } else {
            "No emoji match your search."
        };
        rows.push(
            div()
                .px(px(18.))
                .py(px(22.))
                .text_size(px(13.))
                .text_color(t.ink_muted)
                .child(status)
                .into_any_element(),
        );
    }
    rows.extend(shown.iter().map(|emoji| row(page, emoji, cx)));
    section(Some("Community emoji"), rows, cx)
}

fn row(page: &EmojiPage, emoji: &GuildEmoji, cx: &mut Context<EmojiPage>) -> AnyElement {
    let t = Tokens::get(cx);
    let media = page.session.media();
    let editing = page.row_edit.as_ref().filter(|edit| edit.id() == emoji.id);
    let busy = page.row_request.is_some();
    let danger = t.danger;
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

    // An open editor: what is being changed, then Cancel and the change.
    let editor = |what: AnyElement, act: Stateful<Div>, cx: &Context<EmojiPage>| {
        h_flex()
            .flex_1()
            .min_w_0()
            .gap(px(8.))
            .child(what)
            .child(
                button::raised("emoji-row-cancel", "Cancel", cx)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_row(cx))),
            )
            .child(act)
            .into_any_element()
    };
    let body = match editing {
        Some(RowEdit::Rename { name, .. }) => {
            let input = field(cx).flex_1().child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(4.))
                    .child(Input::new(name).appearance(false).small()),
            );
            let save = if busy {
                button::primary_busy("emoji-rename-save", "Saving", cx)
            } else {
                button::primary("emoji-rename-save", "Save", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.save_rename(window, cx)))
            };
            editor(input.into_any_element(), save, cx)
        }
        Some(RowEdit::Remove { .. }) => {
            let question = div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(13.5))
                .text_color(t.ink)
                .child(format!("Remove :{}: for everyone?", emoji.name));
            let label = if busy { "Removing…" } else { "Remove" };
            let remove = button::tinted_with_icon(
                "emoji-remove-confirm",
                IconName::Trash,
                label,
                danger,
                cx,
            )
            .when(!busy, |button| {
                button.on_click(cx.listener(|this, _, window, cx| this.confirm_remove(window, cx)))
            });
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
        .children(editing.and(page.row_error.clone()).map(|error| {
            div()
                .pl(px(54.))
                .text_size(px(12.))
                .text_color(danger)
                .child(error)
        }))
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
            .map(crate::components::avatar_source);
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
            .opacity(0.)
            .group_hover(group.clone(), |actions| actions.opacity(1.))
            .child(
                icon_button(
                    SharedString::from(format!("emoji-rename-{}", emoji.id)),
                    IconName::Pencil,
                    cx,
                )
                .tip("Rename")
                .on_click(
                    cx.listener(move |this, _, window, cx| this.start_rename(&rename, window, cx)),
                ),
            )
            .child(
                icon_button(
                    SharedString::from(format!("emoji-remove-{}", emoji.id)),
                    IconName::Trash,
                    cx,
                )
                .tip("Remove")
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
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.ink)
                                .child(format!(":{}:", emoji.name)),
                        )
                        .when(emoji.animated, |name| {
                            name.child(
                                div()
                                    .px(px(5.))
                                    .rounded(t.radius(Radius::Chip))
                                    .bg(t.hover)
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.ink_faint)
                                    .child("GIF"),
                            )
                        }),
                )
                .children(
                    uploader.map(|uploader| uploader.text_size(px(12.)).text_color(t.ink_muted)),
                ),
        )
        .children(actions)
        .into_any_element()
}
