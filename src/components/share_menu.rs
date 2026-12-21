//! The unified stream panel above the share capsule's chevron: status and
//! start/stop at the top, presets and resolution/frame-rate radios in the
//! middle, and Screen share settings at the foot.

use gpui_kit::assets::IconName;
use gpui_kit::component::popover::{Popover, PopoverState};
use gpui_kit::component::{Icon, Selectable, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::settings_overlay::SettingsDoor;
use crate::components::share_caps::{Caps, DisplayCaps};
use crate::components::stream_presets;
use crate::components::stream_quality::Knob;
use crate::voice::{Sharing, VoiceCall};
use lemon_theme::controls::button;
use lemon_theme::surface::{Tip as _, raised};
use lemon_theme::tokens::{Radius, Tokens};
use lemon_video::StreamQuality;

const WIDTH: f32 = 308.;

/// `sharing` is `None` while the call is not live, which can't share yet.
pub fn popover(
    call: &Entity<VoiceCall>,
    sharing: Option<Sharing>,
    anchor: Anchor,
    trigger: impl Selectable + IntoElement + 'static,
) -> Popover {
    let call = call.clone();
    Popover::new("share-menu")
        .anchor(anchor)
        .offset(px(8.))
        .appearance(false)
        .trigger(trigger)
        .content(move |_, window, cx| {
            let menu = cx.entity();
            content(&call, sharing, menu, window, cx)
        })
}

fn content(
    call: &Entity<VoiceCall>,
    sharing: Option<Sharing>,
    menu: Entity<PopoverState>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let sent = call.read(cx).share_settings();
    let shown = sent.quality();
    let caps = Caps {
        server: Some(sent.limits),
        display: DisplayCaps::probe(window, cx),
    };

    let head = header(call, sharing, shown, menu.clone(), cx);
    let notes: Vec<String> = [caps.server_note(shown), caps.display_note(shown)]
        .into_iter()
        .flatten()
        .collect();

    let t = Tokens::get(cx);
    let (hover, ink, muted, faint, hairline) =
        (t.hover, t.ink, t.ink_muted, t.ink_faint, t.hairline);
    let control = t.radius(Radius::Control);

    let limit_notes = (!notes.is_empty()).then(|| {
        v_flex()
            .gap(px(4.))
            .px(px(8.))
            .pt(px(6.))
            .border_t_1()
            .border_color(hairline)
            .text_size(px(11.5))
            .text_color(faint)
            .children(notes)
    });

    let settings = div()
        .id("share-menu-settings")
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(30.))
        .px(px(8.))
        .rounded(control)
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(muted)
        .cursor_pointer()
        .hover(move |s| s.bg(hover).text_color(ink))
        .on_click(move |_, window, cx| {
            menu.update(cx, |menu, cx| menu.dismiss(window, cx));
            SettingsDoor::open_screen_share(cx);
        })
        .child(Icon::new(IconName::Settings).size(px(15.)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child("Screen share settings"),
        )
        .child(
            Icon::new(IconName::ChevronRight)
                .size(px(14.))
                .text_color(faint),
        );

    raised(cx)
        .border_1()
        .border_color(hairline)
        .flex()
        .flex_col()
        .w(px(WIDTH))
        .p(px(8.))
        .gap(px(10.))
        .child(head)
        .child(
            v_flex()
                .child(section_label("ENCODER", cx))
                .child(Knob::Encoder.picker(shown, caps, true, cx)),
        )
        .child(
            v_flex()
                .child(section_label("PRESET", cx))
                .child(stream_presets::pills(shown, caps, cx)),
        )
        .child(
            div()
                .flex()
                .gap(px(4.))
                .child(Knob::Resolution.radios(shown, caps, cx))
                .child(Knob::FrameRate.radios(shown, caps, cx)),
        )
        .children(limit_notes)
        .child(
            div()
                .pt(px(6.))
                .border_t_1()
                .border_color(hairline)
                .child(settings),
        )
}

fn section_label(text: &'static str, cx: &App) -> Div {
    div()
        .px(px(8.))
        .pb(px(4.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(Tokens::get(cx).ink_faint)
        .child(text)
}

fn header(
    call: &Entity<VoiceCall>,
    sharing: Option<Sharing>,
    shown: StreamQuality,
    menu: Entity<PopoverState>,
    cx: &App,
) -> Div {
    let t = Tokens::get(cx);
    let (online, idle, danger, ink, faint, hairline) =
        (t.online, t.idle, t.danger, t.ink, t.ink_faint, t.hairline);

    let on = matches!(sharing, Some(Sharing::Live | Sharing::Starting));
    let status = match sharing {
        Some(Sharing::Live | Sharing::Starting) => {
            let starting = sharing == Some(Sharing::Starting);
            let detail = [Knob::Resolution, Knob::FrameRate, Knob::Encoder]
                .map(|knob| knob.value(shown))
                .join(" · ");
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(faint)
                .child(
                    div()
                        .flex_none()
                        .size(px(7.))
                        .rounded_full()
                        .bg(if starting { idle } else { online }),
                )
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink)
                        .child(if starting { "Starting" } else { "Live" }),
                )
                .child(div().min_w_0().truncate().child(detail))
        }
        _ => h_flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .text_size(px(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(ink)
            .child("Screen share"),
    };

    let call = call.clone();
    let action = match sharing {
        Some(Sharing::Live) => button::tinted_with_icon(
            "share-menu-toggle",
            IconName::ScreenShareOff,
            "Stop",
            danger,
            cx,
        )
        .px(px(9.)),
        Some(Sharing::Starting) => button::tinted_with_icon(
            "share-menu-toggle",
            IconName::ScreenShareOff,
            "Cancel",
            danger,
            cx,
        )
        .px(px(9.)),
        _ => button::primary_with_icon("share-menu-toggle", IconName::ScreenShare, "Share", cx)
            .px(px(10.)),
    }
    .h(px(26.))
    .gap(px(5.))
    .text_size(px(12.))
    .map(|button| match sharing {
        None => button
            .opacity(0.45)
            .cursor_default()
            .hover(|s| s)
            .active(|s| s)
            .tip("Available once the call connects"),
        Some(_) => button.on_click(move |_, window, cx| {
            call.update(cx, |call, cx| {
                if on {
                    call.stop_sharing(cx);
                } else {
                    call.share(cx);
                }
            });
            menu.update(cx, |menu, cx| menu.dismiss(window, cx));
        }),
    });

    h_flex()
        .items_center()
        .gap(px(8.))
        .pl(px(6.))
        .pr(px(2.))
        .pb(px(8.))
        .border_b_1()
        .border_color(hairline)
        .child(status)
        .child(action)
}
