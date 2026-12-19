//! "Voice connected": where your call is and how long it has run, with noise
//! suppression and hang up; then who is in it, a meter that moves while they
//! talk, and screen sharing with its stream settings.
//!
//! Its own view, so speaking changes and the clock re-render the panel, not
//! the dock.

use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::call_faces::call_faces;
use crate::components::share_settings_menu;
use crate::components::voice_members::{VoiceMembers, VoiceMembersChanged};
use crate::design::button;
use crate::design::surface::{Tip as _, capsule, icon_button, plain_button, toggled};
use crate::design::tokens::{Radius, Tokens};
use crate::design::waveform::Waveform;
use crate::voice::{CallState, Sharing, VoiceCall, denoise};

const TILE: f32 = 34.;

pub struct VoicePanel {
    call: Entity<VoiceCall>,
    voice: Entity<VoiceMembers>,
    /// The server the call is in, which can differ from the one open.
    guild: SharedString,
    /// Isolated leaf views so speaking rings, the 1 Hz elapsed clock, and the
    /// 60-144 Hz waveform never re-render the surrounding panel.
    clock: Entity<CallClock>,
    faces: Entity<CallFaces>,
    waveform: Entity<Waveform>,
    _subscriptions: [Subscription; 3],
}

struct CallClock {
    call: Entity<VoiceCall>,
    joined: Instant,
    _sub: Subscription,
    _clock: Task<()>,
}

impl CallClock {
    fn new(call: Entity<VoiceCall>, cx: &mut Context<Self>) -> Self {
        let _sub = cx.observe(&call, |_, _, cx| cx.notify());
        let _clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep = this
                    .update(cx, |this, cx| {
                        if matches!(this.call.read(cx).state(), CallState::Live(_)) {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !keep {
                    break;
                }
            }
        });
        Self {
            call,
            joined: Instant::now(),
            _sub,
            _clock,
        }
    }
}

impl Render for CallClock {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !matches!(self.call.read(cx).state(), CallState::Live(_)) {
            return Empty.into_any_element();
        }
        div()
            .font_family("IBM Plex Mono")
            .text_size(px(10.5))
            .text_color(Tokens::get(cx).ink_faint)
            .child(clock(self.joined.elapsed()))
            .into_any_element()
    }
}

struct CallFaces {
    call: Entity<VoiceCall>,
    voice: Entity<VoiceMembers>,
    _subs: [Subscription; 3],
}

impl CallFaces {
    fn new(call: Entity<VoiceCall>, voice: Entity<VoiceMembers>, cx: &mut Context<Self>) -> Self {
        let speaking = call.read(cx).speaking_state().clone();
        let _subs = [
            cx.observe(&call, |_, _, cx| cx.notify()),
            cx.observe(&speaking, |_, _, cx| cx.notify()),
            cx.subscribe(&voice, |this, _, event: &VoiceMembersChanged, cx| {
                if event.affects_channel(this.call.read(cx).channel_id()) {
                    cx.notify();
                }
            }),
        ];
        Self { call, voice, _subs }
    }
}

impl Render for CallFaces {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.call.read(cx);
        let speaking = state.speaking_state().read(cx);
        let members = self.voice.read(cx).in_call(state);
        call_faces(&members, speaking, cx)
    }
}

/// Asks to show the call in the content sheet.
pub struct ShowCall;

impl EventEmitter<ShowCall> for VoicePanel {}

impl VoicePanel {
    pub fn new(
        call: Entity<VoiceCall>,
        voice: Entity<VoiceMembers>,
        guild: SharedString,
        cx: &mut Context<Self>,
    ) -> Self {
        let clock = cx.new(|cx| CallClock::new(call.clone(), cx));
        let faces = cx.new(|cx| CallFaces::new(call.clone(), voice.clone(), cx));
        let waveform = cx.new(|_| Waveform::new(9, 16., "voice-panel-wave"));
        let speaking = call.read(cx).speaking_state().clone();
        let subscriptions = [
            cx.observe(&call, |this, _, cx| {
                this.sync_waveform(cx);
                cx.notify();
            }),
            // Speaking updates only drive the waveform leaf view; `CallFaces`
            // observes `speaking` directly, so `VoicePanel` stays clean.
            cx.observe(&speaking, |this, _, cx| {
                this.sync_waveform(cx);
            }),
            cx.subscribe(&voice, |this, _, event: &VoiceMembersChanged, cx| {
                if event.affects_channel(this.call.read(cx).channel_id()) {
                    this.sync_waveform(cx);
                }
            }),
        ];
        let this = Self {
            call,
            voice,
            guild,
            clock,
            faces,
            waveform,
            _subscriptions: subscriptions,
        };
        this.sync_waveform(cx);
        this
    }

    fn sync_waveform(&self, cx: &mut Context<Self>) {
        let state = self.call.read(cx);
        let speaking = state.speaking_state().read(cx);
        let members = self.voice.read(cx).in_call(state);
        let talking = members
            .iter()
            .any(|member| speaking.contains(&member.connection_id));
        self.waveform
            .update(cx, |waveform, cx| waveform.set_talking(talking, cx));
    }
}

impl Render for VoicePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let (danger, hover) = (t.danger, t.hover);
        let (share, leave) = (self.call.clone(), self.call.clone());

        let header = div()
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
                    .rounded(t.radius(Radius::Control))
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
                            .flex()
                            .items_baseline()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(color)
                                    .child(title),
                            )
                            .child(self.clock.clone()),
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
                .on_click(cx.listener(move |_, _, _, cx| {
                    denoise::set_active(!suppress);
                    cx.notify();
                })),
            )
            .child(
                plain_button("hang-up", IconName::PhoneOff, cx)
                    .hover(move |s| s.bg(danger.opacity(0.16)).text_color(danger))
                    .tip("Disconnect")
                    .on_click(move |_, _, cx| leave.update(cx, |call, cx| call.leave(cx))),
            );

        let room = div()
            .id("show-call")
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .h(px(TILE))
            .px(px(6.))
            .rounded(t.radius(Radius::Control))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .tip("Show call")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ShowCall)))
            .child(self.faces.clone())
            .child(div().flex_1())
            .child(self.waveform.clone());

        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(10.))
            .pb(px(10.))
            .child(header)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(room)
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
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(TILE))
                            .rounded(t.radius(Radius::Control))
                            .child(share_settings_menu::button(&self.call)),
                    ),
            )
    }
}

/// A quick tile: a lit capsule that turns green while its switch is on.
fn tile(id: &'static str, icon: IconName, on: bool, cx: &App) -> Stateful<Div> {
    let online = Tokens::get(cx).online;
    let tile = button::icon_tile(id, icon, cx).size(px(TILE));
    toggled(tile, on, online)
}

/// `m:ss`, or `h:mm:ss` past an hour.
fn clock(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::clock;
    use std::time::Duration;

    #[test]
    fn clock_shows_hours_only_past_one() {
        assert_eq!(clock(Duration::from_secs(5)), "0:05");
        assert_eq!(clock(Duration::from_secs(768)), "12:48");
        assert_eq!(clock(Duration::from_secs(3725)), "1:02:05");
    }
}
