//! Emoji picked but not yet added: name each one, then add them together.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Draft, EmojiPage, Source, import, preview};
use crate::components::settings_overlay::layout::{field, section};
use lemon_theme::controls::button;
use lemon_theme::surface::{Tip as _, icon_button};
use lemon_theme::tokens::Tokens;

pub(super) fn card(
    page: &EmojiPage,
    window: &mut Window,
    cx: &mut Context<EmojiPage>,
) -> AnyElement {
    let mut rows: Vec<AnyElement> = page
        .drafts
        .iter()
        .map(|draft| row(draft, page.uploading.is_some(), window, cx))
        .collect();
    let count = page.drafts.len();
    let label = match count {
        1 => "Add emoji".to_owned(),
        n => format!("Add {n} emoji"),
    };
    let t = Tokens::get(cx);
    rows.push(
        h_flex()
            .px(px(18.))
            .py(px(12.))
            .gap(px(10.))
            .items_center()
            .justify_end()
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.5))
                    .text_color(t.ink_muted)
                    .child("Names can use letters, numbers and underscores."),
            )
            .child(if page.uploading.is_some() {
                button::primary_busy("emoji-add-drafts", "Adding…", cx)
            } else {
                button::primary_with_icon("emoji-add-drafts", IconName::Upload, label, cx)
                    .on_click(cx.listener(|this, _, window, cx| this.upload(window, cx)))
            })
            .into_any_element(),
    );
    section(Some("Ready to add"), rows, cx)
}

fn row(draft: &Draft, busy: bool, window: &mut Window, cx: &mut Context<EmojiPage>) -> AnyElement {
    let (image, origin) = match &draft.source {
        Source::File(path) => (
            Some(ImageSource::from(path.clone())),
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
        ),
        Source::SevenTv(emote) => {
            let source = import::emote_image(emote, ("emoji-draft", draft.key).into(), window, cx);
            let origin = match emote.owner() {
                Some(owner) => format!("7TV · {owner}"),
                None => "7TV".into(),
            };
            (source, origin)
        }
    };
    let key = draft.key;
    let t = Tokens::get(cx);
    let top = h_flex()
        .gap(px(10.))
        .items_center()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(3.))
                .child(
                    field(cx).w_full().child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(px(4.))
                            .child(Input::new(&draft.name).appearance(false).small()),
                    ),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(if draft.error.is_some() {
                            t.danger
                        } else {
                            t.ink_faint
                        })
                        .child(draft.error.clone().unwrap_or(origin)),
                ),
        )
        .child(
            icon_button(("emoji-draft-remove", key), IconName::Close, cx)
                .flex_none()
                .tip("Don’t add")
                .when(!busy, |button| {
                    button.on_click(cx.listener(move |this, _, _, cx| this.remove_draft(key, cx)))
                }),
        );
    v_flex()
        .px(px(18.))
        .py(px(12.))
        .gap(px(10.))
        .child(top)
        .child(preview::strip(image, window, cx))
        .into_any_element()
}
