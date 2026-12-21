use gpui_kit::assets::IconName;
use gpui_kit::component::popover::{Popover, PopoverState};
use gpui_kit::component::{Icon, Selectable, h_flex, v_flex};
use gpui_kit::*;

use crate::call::{Sharing, VoiceCall};
use crate::settings::overlay::SettingsDoor;
use crate::stream::presets;
use crate::stream::quality::Knob;
use crate::stream::share_caps::{Caps, DisplayCaps};
use lemon_components::button::Button;
use lemon_components::card::section_label;
use lemon_theme::surface::raised;
use lemon_theme::tokens::{Radius, TextSize, Tokens};
use lemon_video::StreamQuality;

const WIDTH: f32 = 308.;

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
            .text_size(TextSize::Caption)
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
        .text_size(TextSize::Body)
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
                .gap(px(4.))
                .child(section_label(Knob::Encoder.label(), cx).px(px(8.)))
                .child(Knob::Encoder.picker(shown, caps, true)),
        )
        .child(
            v_flex()
                .gap(px(4.))
                .child(section_label("Preset", cx).px(px(8.)))
                .child(presets::picker(shown, caps)),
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

fn header(
    call: &Entity<VoiceCall>,
    sharing: Option<Sharing>,
    shown: StreamQuality,
    menu: Entity<PopoverState>,
    cx: &App,
) -> Div {
    let t = Tokens::get(cx);
    let (online, idle, ink, faint, hairline) = (t.online, t.idle, t.ink, t.ink_faint, t.hairline);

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
                .text_size(TextSize::Caption)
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
            .text_size(TextSize::Body)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(ink)
            .child("Screen share"),
    };

    let call = call.clone();
    let action = match sharing {
        Some(Sharing::Live) => Button::new("share-menu-toggle", "Stop")
            .icon(IconName::ScreenShareOff)
            .danger(),
        Some(Sharing::Starting) => Button::new("share-menu-toggle", "Cancel")
            .icon(IconName::ScreenShareOff)
            .danger(),
        _ => Button::new("share-menu-toggle", "Share")
            .icon(IconName::ScreenShare)
            .primary(),
    }
    .small();
    let action = match sharing {
        None => action
            .disabled(true)
            .tip("Available once the call connects"),
        Some(_) => action.on_click(move |_, window, cx| {
            call.update(cx, |call, cx| {
                if on {
                    call.stop_sharing(cx);
                } else {
                    call.share(cx);
                }
            });
            menu.update(cx, |menu, cx| menu.dismiss(window, cx));
        }),
    };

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
