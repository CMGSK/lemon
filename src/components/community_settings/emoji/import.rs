//! The two ways in: image files from this computer, and emotes from 7TV.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Icon, Sizable as _, h_flex, spinner::Spinner, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{EmojiPage, Source};
use crate::components::animated_image;
use crate::components::settings_overlay::layout::section;
use crate::components::seven_tv::{Emote, Sort};
use crate::design::button;
use crate::design::segmented::segmented;
use crate::design::surface::Tip as _;
use crate::design::tokens::{Radius, Tokens};

const TILE: Pixels = px(76.);

pub(super) fn upload_card(page: &EmojiPage, cx: &mut Context<EmojiPage>) -> AnyElement {
    let t = Tokens::get(cx);
    let (accent, hairline, ink, muted) = (t.accent, t.hairline, t.ink, t.ink_muted);
    let kb = page.limits.max_bytes / 1024;
    let dropzone = v_flex()
        .id("emoji-dropzone")
        .m(px(14.))
        .py(px(22.))
        .px(px(18.))
        .gap(px(10.))
        .items_center()
        .rounded(t.radius(Radius::Control))
        .border_1()
        .border_dashed()
        .border_color(hairline)
        .bg(t.well.opacity(0.5))
        .drag_over::<ExternalPaths>(move |style, _, _, _| {
            style.border_color(accent).bg(accent.opacity(0.08))
        })
        .child(
            div()
                .size(px(40.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(t.radius(Radius::Control))
                .bg(t.accent_wash)
                .child(
                    Icon::new(IconName::Upload)
                        .size(px(18.))
                        .text_color(t.accent_text),
                ),
        )
        .child(
            v_flex()
                .items_center()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ink)
                        .child("Drop images here"),
                )
                .child(div().text_size(px(12.5)).text_color(muted).child(format!(
                    "PNG, JPEG, GIF or WebP under {kb} KB. Stills are scaled to 128 × 128."
                ))),
        )
        .child(if page.picking.is_some() {
            button::primary_busy("emoji-choose", "Choose files", cx)
        } else {
            button::primary_with_icon("emoji-choose", IconName::Image, "Choose files", cx)
                .on_click(cx.listener(|this, _, window, cx| this.pick_files(window, cx)))
        });

    let used = page.guild.read(cx).emojis.len();
    let slots = page.limits.slots.max(1);
    let fill = (used as f32 / slots as f32).clamp(0., 1.);
    let meter = v_flex()
        .px(px(18.))
        .py(px(14.))
        .gap(px(8.))
        .child(
            h_flex()
                .justify_between()
                .text_size(px(13.))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ink)
                        .child("Emoji slots"),
                )
                .child(
                    div()
                        .text_color(muted)
                        .child(format!("{used} of {} used", page.limits.slots)),
                ),
        )
        .child(
            div().w_full().h(px(5.)).rounded_full().bg(t.well).child(
                div()
                    .h_full()
                    .w(relative(fill))
                    .rounded_full()
                    .bg(if fill >= 1. { t.danger } else { accent }),
            ),
        );

    let mut rows = vec![dropzone.into_any_element(), meter.into_any_element()];
    if let Some(notice) = &page.upload_notice {
        rows.push(notice_line(notice.clone(), muted).into_any_element());
    }
    section(Some("Upload"), rows, cx)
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
    let searching = page.searching.is_some();
    let bar = h_flex()
        .px(px(14.))
        .py(px(12.))
        .gap(px(8.))
        .items_center()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .h(px(32.))
                .px(px(10.))
                .gap(px(6.))
                .items_center()
                .rounded(t.radius(Radius::Control))
                .bg(t.well)
                .shadow(vec![t.edge()])
                .child(
                    Icon::new(IconName::Search)
                        .size(px(13.))
                        .text_color(t.ink_faint)
                        .flex_none(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&page.search).appearance(false).small()),
                )
                .when(searching, |bar| {
                    bar.child(Spinner::new().small().color(t.ink_faint))
                }),
        )
        .child({
            let handle = cx.entity().downgrade();
            segmented(
                "seven-tv-sort",
                [(Sort::Top, "Top"), (Sort::Trending, "Trending")],
                page.sort,
            )
            .build(cx, move |sort, window, cx| {
                handle
                    .update(cx, |page, cx| page.set_sort(sort, window, cx))
                    .ok();
            })
        })
        .child(
            button::raised("seven-tv-search", "Search", cx)
                .on_click(cx.listener(|this, _, window, cx| this.search_seven_tv(window, cx))),
        );

    let mut rows = vec![bar.into_any_element()];
    if let Some(notice) = &page.search_notice {
        rows.push(notice_line(notice.clone(), t.ink_muted).into_any_element());
    }
    if !page.found.is_empty() {
        let tiles = page
            .found
            .iter()
            .zip(images)
            .enumerate()
            .map(|(index, (emote, image))| {
                let drafted = page.drafted(&Source::SevenTv(emote.clone()));
                let choice = emote.clone();
                v_flex()
                    .id(("seven-tv-emote", index))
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
                            .text_size(px(11.5))
                            .text_color(t.ink_muted)
                            .child(emote.name.clone()),
                    )
                    .child(
                        h_flex()
                            .gap(px(3.))
                            .items_center()
                            .text_size(px(10.5))
                            .text_color(t.ink_faint)
                            .child(Icon::new(IconName::Users).size(px(10.)))
                            .child(short_count(emote.channels())),
                    )
                    .into_any_element()
            });
        let count = page.found.len();
        rows.push(
            v_flex()
                .px(px(14.))
                .py(px(12.))
                .gap(px(10.))
                .child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(t.ink_muted)
                                .child(format!("{count} found. Click an emote to add it.")),
                        )
                        .when(count > 1, |head| {
                            head.child(
                                button::raised_with_icon(
                                    "seven-tv-add-all",
                                    IconName::Plus,
                                    format!("Add all {count}"),
                                    cx,
                                )
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.add_all_found(window, cx)
                                    }),
                                ),
                            )
                        }),
                )
                .child(h_flex().flex_wrap().gap(px(4.)).children(tiles))
                .into_any_element(),
        );
    }
    section(Some("Import from 7TV"), rows, cx)
}

pub(super) fn notice_line(text: String, color: Hsla) -> Div {
    div()
        .px(px(18.))
        .py(px(10.))
        .text_size(px(12.5))
        .text_color(color)
        .child(text)
}

/// An emote's picture, playing when it is animated and motion is allowed, and
/// its still thumbnail until the first frame arrives.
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
        .and_then(|url| animated_image::frame(key, &SharedString::from(url), window, cx))
        .and_then(Result::ok);
    frame
        .map(ImageSource::from)
        .or_else(|| emote.thumbnail().map(ImageSource::from))
}

/// "PepeLaugh by mistrzu · 125K channels"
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

/// 950, 1.2K, 124K, 3.4M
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
