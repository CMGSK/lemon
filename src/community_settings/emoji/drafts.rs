use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::{Draft, EmojiPage, Source, import, preview};
use lemon_components::button::{Button, IconButton};
use lemon_components::card::{Card, card_row};
use lemon_components::feedback::Note;
use lemon_components::field::TextField;

pub(super) fn card(
    page: &EmojiPage,
    window: &mut Window,
    cx: &mut Context<EmojiPage>,
) -> AnyElement {
    let rows: Vec<AnyElement> = page
        .drafts
        .iter()
        .map(|draft| row(draft, page.uploading.is_some(), window, cx))
        .collect();
    let count = page.drafts.len();
    let label = match count {
        1 => "Add emoji".to_owned(),
        n => format!("Add {n} emoji"),
    };
    let add = Button::new("emoji-add-drafts", label)
        .icon(IconName::Upload)
        .primary()
        .busy(page.uploading.is_some())
        .on_click(cx.listener(|this, _, window, cx| this.upload(window, cx)));
    Card::new()
        .title("Ready to add")
        .rows(rows)
        .row(
            card_row().child(
                h_flex()
                    .w_full()
                    .gap(px(12.))
                    .items_center()
                    .justify_between()
                    .child(Note::new("Names can use letters, numbers and underscores."))
                    .child(add),
            ),
        )
        .into_any_element()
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
    let note = match draft.error.clone() {
        Some(error) => Note::error(error),
        None => Note::new(origin),
    };
    let top = h_flex()
        .gap(px(8.))
        .items_start()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(4.))
                .child(TextField::new(&draft.name).label("Emoji name"))
                .child(note),
        )
        .child(
            IconButton::new(("emoji-draft-remove", key), IconName::Close, "Don’t add")
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| this.remove_draft(key, cx))),
        );
    card_row()
        .gap(px(10.))
        .child(top)
        .child(preview::strip(image, window, cx))
        .into_any_element()
}
