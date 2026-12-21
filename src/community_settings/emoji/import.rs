use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{EmojiPage, Source};
use crate::emoji::seven_tv::{Emote, Sort};
use lemon_components::button::Button;
use lemon_components::card::{Card, card_row};
use lemon_components::choice::Segmented;
use lemon_components::control::focusable;
use lemon_components::dropzone::Dropzone;
use lemon_components::feedback::Note;
use lemon_components::field::TextField;
use lemon_components::meter::Meter;
use lemon_components::picture;
use lemon_theme::surface::Tip as _;
use lemon_theme::tokens::{Radius, TextSize, Tokens};

const TILE: Pixels = px(76.);

pub(super) fn upload_card(page: &EmojiPage, cx: &mut Context<EmojiPage>) -> AnyElement {
    let kb = page.limits.max_bytes / 1024;
    let dropzone = Dropzone::new(
        "emoji-dropzone",
        "Drop images here",
        format!("PNG, JPEG, GIF or WebP under {kb} KB. Stills are scaled to 128 × 128."),
        Button::new("emoji-choose", "Choose files")
            .icon(IconName::Image)
            .primary()
            .busy(page.picking.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.pick_files(window, cx))),
    );
    let used = page.guild.read(cx).emojis.len();
    let notice = page.upload_notice.clone().map(notice_row);
    Card::new()
        .title("Upload")
        .row(card_row().child(dropzone))
        .row(card_row().child(Meter::new("Emoji slots", used, page.limits.slots)))
        .rows(notice)
        .into_any_element()
}

pub(super) fn seven_tv_card(
    page: &EmojiPage,
    window: &mut Window,
    cx: &mut Context<EmojiPage>,
) -> AnyElement {
    let images: Vec<_> = page
        .found
        .iter()
        .enumerate()
        .map(|(index, emote)| emote_image(emote, ("seven-tv-emote", index).into(), window, cx))
        .collect();
    let t = Tokens::get(cx);
    let handle = cx.entity().downgrade();
    let sort = Segmented::new(
        "seven-tv-sort",
        [(Sort::Top, "Top"), (Sort::Trending, "Trending")],
        page.sort,
    )
    .on_select(move |sort, window, cx| {
        handle
            .update(cx, |page, cx| page.set_sort(sort, window, cx))
            .ok();
    });
    let bar = card_row().child(
        h_flex()
            .w_full()
            .gap(px(8.))
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(TextField::search(&page.search).label("Search 7TV")),
            )
            .child(sort)
            .child(
                Button::new("seven-tv-search", "Search")
                    .busy(page.searching.is_some())
                    .on_click(cx.listener(|this, _, window, cx| this.search_seven_tv(window, cx))),
            ),
    );

    let mut rows = vec![bar.into_any_element()];
    rows.extend(page.search_notice.clone().map(notice_row));
    if !page.found.is_empty() {
        let tiles = page
            .found
            .iter()
            .zip(images)
            .enumerate()
            .map(|(index, (emote, image))| {
                let drafted = page.drafted(&Source::SevenTv(emote.clone()));
                let choice = emote.clone();
                let tile = v_flex()
                    .id(("seven-tv-emote", index))
                    .role(Role::Button)
                    .aria_label(emote.name.clone())
                    .w(TILE)
                    .p(px(6.))
                    .gap(px(5.))
                    .items_center()
                    .rounded(t.radius(Radius::Control))
                    .cursor_pointer()
                    .hover(|tile| tile.bg(t.hover))
                    .when(drafted, |tile| {
                        tile.bg(t.accent_wash).border_1().border_color(t.accent)
                    })
                    .tip(tile_tip(emote))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.add_emote(choice.clone(), window, cx)
                    }))
                    .child(
                        div()
                            .size(px(40.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .children(image.map(|source| {
                                img(source).size_full().object_fit(ObjectFit::Contain)
                            })),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_center()
                            .text_size(TextSize::Caption)
                            .text_color(t.ink_muted)
                            .child(emote.name.clone()),
                    )
                    .child(
                        h_flex()
                            .gap(px(3.))
                            .items_center()
                            .text_size(TextSize::Micro)
                            .text_color(t.ink_faint)
                            .child(Icon::new(IconName::Users).size(px(10.)))
                            .child(short_count(emote.channels())),
                    );
                focusable(tile, Vec::new(), t.accent_text).into_any_element()
            });
        let count = page.found.len();
        rows.push(
            card_row()
                .gap(px(10.))
                .child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .child(Note::new(format!(
                            "{count} found. Click an emote to add it."
                        )))
                        .when(count > 1, |head| {
                            head.child(
                                Button::new("seven-tv-add-all", format!("Add all {count}"))
                                    .icon(IconName::Plus)
                                    .small()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.add_all_found(window, cx)
                                    })),
                            )
                        }),
                )
                .child(h_flex().flex_wrap().gap(px(4.)).children(tiles))
                .into_any_element(),
        );
    }
    Card::new()
        .title("Import from 7TV")
        .rows(rows)
        .into_any_element()
}

pub(super) fn notice_row(text: String) -> AnyElement {
    card_row().child(Note::new(text)).into_any_element()
}

pub(super) fn emote_image(
    emote: &Emote,
    key: ElementId,
    window: &mut Window,
    cx: &mut App,
) -> Option<ImageSource> {
    let frame = emote
        .animated()
        .then(|| emote.animation())
        .flatten()
        .filter(|_| !cx.reduce_motion())
        .and_then(|url| picture::frame(key, &SharedString::from(url), window, cx))
        .and_then(Result::ok);
    frame
        .map(ImageSource::from)
        .or_else(|| emote.thumbnail().map(ImageSource::from))
}

fn tile_tip(emote: &Emote) -> String {
    let by = emote
        .owner()
        .map(|owner| format!(" by {owner}"))
        .unwrap_or_default();
    format!(
        "{}{by} · {} channels",
        emote.name,
        short_count(emote.channels())
    )
}

fn short_count(count: u64) -> String {
    let (value, unit) = match count {
        0..1_000 => return count.to_string(),
        1_000..1_000_000 => (count as f64 / 1_000., "K"),
        _ => (count as f64 / 1_000_000., "M"),
    };
    if value < 10. {
        format!("{:.1}{unit}", (value * 10.).floor() / 10.).replace(".0", "")
    } else {
        format!("{}{unit}", value.floor())
    }
}
