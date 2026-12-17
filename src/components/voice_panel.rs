//! "Voice connected": where your call is, with noise suppression and hang
//! up, and quick tiles for sharing your screen, its stream settings, and the
//! call itself.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::ClickHandler;
use crate::components::share_settings_menu;
use crate::design::surface::{Tip as _, capsule, icon_button, plain_button, toggled};
use crate::design::tokens::{CONTROL_RADIUS, Tokens};
use crate::voice::{CallState, Sharing, VoiceCall, denoise};

#[derive(IntoElement)]
pub struct VoicePanel {
    call: Entity<VoiceCall>,
    guild: SharedString,
    on_show: ClickHandler,
}

impl VoicePanel {
    pub fn new(
        call: Entity<VoiceCall>,
        guild: SharedString,
        on_show: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            call,
            guild,
            on_show: Box::new(on_show),
        }
    }
}

impl RenderOnce for VoicePanel {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let state = self.call.read(cx);
        let (title, color, icon) = match state.state() {
            CallState::Joining => ("Connecting…", t.idle, IconName::SignalMedium),
            CallState::Live(_) => ("Voice connected", t.online, IconName::SignalHigh),
            CallState::Failed(_) => ("Couldn't connect", t.danger, IconName::SignalLow),
        };
        let detail = match state.state() {
            CallState::Failed(error) => error.clone(),
            _ => format!("{} / {}", state.name(), self.guild).into(),
        };
        let sharing = match state.state() {
            CallState::Live(live) => Some(live.sharing()),
            _ => None,
        };
        let share_on = sharing.is_some_and(|sharing| sharing != Sharing::Off);
        let suppress = denoise::active();
        let danger = t.danger;
        let (share, leave) = (self.call.clone(), self.call.clone());

        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(10.))
            .pb(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(32.))
                            .rounded(t.radius(10.))
                            .bg(color.opacity(0.16))
                            .text_color(color)
                            .child(Icon::new(icon).size(px(16.))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(color)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(t.ink_faint)
                                    .truncate()
                                    .child(detail),
                            ),
                    )
                    .child(
                        toggled(
                            icon_button("noise-suppression", IconName::AudioWaveform, cx),
                            suppress,
                            t.online,
                        )
                        .tip(if suppress {
                            "Noise suppression on"
                        } else {
                            "Noise suppression off"
                        })
                        .on_click(move |_, window, _| {
                            denoise::set_active(!suppress);
                            window.refresh();
                        }),
                    )
                    .child(
                        plain_button("hang-up", IconName::PhoneOff, cx)
                            .hover(move |s| s.bg(danger.opacity(0.16)).text_color(danger))
                            .tip("Disconnect")
                            .on_click(move |_, _, cx| leave.update(cx, |call, cx| call.leave(cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(
                        tile(
                            "share-tile",
                            if share_on {
                                IconName::ScreenShareOff
                            } else {
                                IconName::ScreenShare
                            },
                            share_on,
                            cx,
                        )
                        .tip(match sharing {
                            Some(Sharing::Live) => "Stop sharing",
                            Some(Sharing::Starting) => "Cancel sharing",
                            _ => "Share screen",
                        })
                        // Sharing waits for the call to go live.
                        .when(sharing.is_none(), |tile| tile.opacity(0.45))
                        .on_click(move |_, _, cx| {
                            share.update(cx, |call, cx| {
                                if share_on {
                                    call.stop_sharing(cx);
                                } else {
                                    call.share(cx);
                                }
                            })
                        }),
                    )
                    .child(
                        capsule(div(), cx)
                            .flex()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .h(px(34.))
                            .rounded(t.radius(CONTROL_RADIUS + 1.))
                            .child(share_settings_menu::button(&self.call)),
                    )
                    .child(
                        tile("show-call", IconName::LayoutGrid, false, cx)
                            .tip("Show call")
                            .on_click(self.on_show),
                    ),
            )
    }
}

/// A quick tile: a lit capsule that turns green while its switch is on.
fn tile(id: &'static str, icon: IconName, on: bool, cx: &App) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let (lift, ink) = (t.ink.opacity(0.06), t.ink);
    let tile = capsule(plain_button(id, icon, cx), cx)
        .flex_1()
        .h(px(34.))
        .rounded(t.radius(CONTROL_RADIUS + 1.))
        .hover(move |s| s.bg(lift).text_color(ink));
    toggled(tile, on, t.online)
}
