//! The call island: a pill at the head of the conversation while you're in a
//! call, so the room and its controls are one glance and one click away from
//! any channel.
//!
//! Its own view, so speaking changes and the clock re-render a pill, not the
//! window.

use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::user_avatar::{UserAvatar, corner};
use crate::components::voice_members::{VoiceMembers, VoiceMembersChanged};
use crate::design::surface::{Tip as _, plain_button, press_guard, raised};
use crate::design::tokens::Tokens;
use crate::design::waveform::Waveform;
use crate::voice::{CallState, Sharing, VoiceCall};

/// The most faces the pill shows before counting the rest.
const FACES: usize = 5;

pub struct CallBar {
    call: Entity<VoiceCall>,
    voice: Entity<VoiceMembers>,
    joined: Instant,
    _subscriptions: [Subscription; 3],
    _clock: Task<()>,
}

/// Asks to show the call in the content sheet.
pub struct ShowCall;

impl EventEmitter<ShowCall> for CallBar {}

impl CallBar {
    pub fn new(
        call: Entity<VoiceCall>,
        voice: Entity<VoiceMembers>,
        cx: &mut Context<Self>,
    ) -> Self {
        let speaking = call.read(cx).speaking_state().clone();
        let subscriptions = [
            cx.observe(&call, |_, _, cx| cx.notify()),
            cx.observe(&speaking, |_, _, cx| cx.notify()),
            cx.subscribe(&voice, |this, _, event: &VoiceMembersChanged, cx| {
                if event.affects_channel(this.call.read(cx).channel_id()) {
                    cx.notify();
                }
            }),
        ];
        // The timer ticks once a second; nothing else animates while quiet.
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        Self {
            call,
            voice,
            joined: Instant::now(),
            _subscriptions: subscriptions,
            _clock: clock,
        }
    }
}

impl Render for CallBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let call = self.call.read(cx);
        let speaking = call.speaking_state().read(cx);
        let members = self.voice.read(cx).in_call(call);
        let talking = members
            .iter()
            .any(|member| speaking.contains(&member.connection_id));
        let (status, status_color) = match call.state() {
            CallState::Joining => ("Connecting…".into(), t.idle),
            CallState::Failed(error) => (error.clone(), t.danger),
            CallState::Live(_) => (clock(self.joined.elapsed()).into(), t.ink_faint),
        };
        let sharing = match call.state() {
            CallState::Live(live) => Some(live.sharing()),
            _ => None,
        };
        let (muted, deafened) = (call.muted(), call.deafened());

        let mut shadow = t.float_shadow();
        if talking {
            shadow.push(BoxShadow {
                color: t.online.opacity(0.35),
                offset: point(px(0.), px(0.)),
                blur_radius: px(0.),
                spread_radius: px(1.),
                inset: true,
            });
        }
        let faces = members.iter().take(FACES).enumerate().map(|(i, member)| {
            let lit = speaking.contains(&member.connection_id);
            div()
                .when(i > 0, |face| face.ml(px(-5.)))
                .rounded(corner(px(23.), cx))
                .border(px(1.5))
                .border_color(if lit { t.online } else { t.raised })
                .child(
                    UserAvatar::new(member.author.name.clone(), member.author.avatar.clone())
                        .size(px(20.)),
                )
        });
        let more = members.len().saturating_sub(FACES);

        let summary = div()
            .id("call-summary")
            .flex()
            .items_center()
            .gap(px(8.))
            .pr(px(4.))
            .cursor_pointer()
            .tip("Show call")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ShowCall)))
            .child(live_dot(talking, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .max_w(px(180.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.ink)
                            .child(call.name().clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family("IBM Plex Mono")
                            .text_size(px(10.5))
                            .text_color(status_color)
                            .child(status),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .children(faces)
                    .when(more > 0, |stack| {
                        stack.child(
                            div()
                                .ml(px(4.))
                                .text_size(px(11.))
                                .text_color(t.ink_faint)
                                .child(format!("+{more}")),
                        )
                    }),
            )
            .child(Waveform {
                talking,
                bars: 9,
                height: 18.,
                id: "call-bar-wave",
            });

        let handle = self.call.clone();
        let act = move |f: fn(&mut VoiceCall, &mut Context<VoiceCall>)| {
            let handle = handle.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| handle.update(cx, f)
        };
        let share_on = sharing.is_some_and(|sharing| sharing != Sharing::Off);
        let pill = press_guard(raised(cx).id("call-bar"))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(46.))
            .pl(px(14.))
            .pr(px(7.))
            .rounded(t.radius(999.))
            .shadow(shadow)
            .child(summary)
            .child(div().w(px(1.)).h(px(20.)).mx(px(4.)).bg(t.hairline))
            .child(
                control(
                    "bar-mute",
                    if muted {
                        IconName::MicOff
                    } else {
                        IconName::Mic
                    },
                    muted.then_some(t.danger),
                    cx,
                )
                .tip(if muted { "Unmute" } else { "Mute" })
                .on_click(act(|call, cx| call.toggle_mute(cx))),
            )
            .child(
                control(
                    "bar-deafen",
                    if deafened {
                        IconName::HeadphoneOff
                    } else {
                        IconName::Headphones
                    },
                    deafened.then_some(t.danger),
                    cx,
                )
                .tip(if deafened { "Undeafen" } else { "Deafen" })
                .on_click(act(|call, cx| call.toggle_deafen(cx))),
            )
            .when_some(sharing, |pill, sharing| {
                pill.child(
                    control(
                        "bar-share",
                        if share_on {
                            IconName::ScreenShareOff
                        } else {
                            IconName::ScreenShare
                        },
                        share_on.then_some(t.online),
                        cx,
                    )
                    .tip(match sharing {
                        Sharing::Live => "Stop sharing",
                        Sharing::Starting => "Cancel sharing",
                        Sharing::Off => "Share screen",
                    })
                    .on_click(if share_on {
                        act(|call, cx| call.stop_sharing(cx))
                    } else {
                        act(|call, cx| call.share(cx))
                    }),
                )
            })
            .child(
                plain_button("bar-leave", IconName::PhoneOff, cx)
                    .ml(px(4.))
                    .w(px(46.))
                    .h(px(32.))
                    .rounded(t.radius(999.))
                    .bg(t.danger)
                    .text_color(white())
                    .hover(|s| s.opacity(0.88))
                    .tip("Disconnect")
                    .on_click(act(|call, cx| call.leave(cx))),
            );
        // Its own row under the header, so messages never slide beneath it.
        div()
            .flex()
            .flex_none()
            .justify_center()
            .pt(px(4.))
            .pb(px(6.))
            .child(pill)
    }
}

/// A round control; `lit` colors it while its switch is on.
fn control(id: &'static str, icon: IconName, lit: Option<Hsla>, cx: &App) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let (hover, ink) = (t.hover, t.ink);
    let button = plain_button(id, icon, cx)
        .size(px(32.))
        .rounded(t.radius(999.));
    match lit {
        Some(color) => button
            .bg(color.opacity(0.16))
            .text_color(color)
            .hover(move |s| s.bg(color.opacity(0.24))),
        None => button.hover(move |s| s.bg(hover).text_color(ink)),
    }
}

/// The call's green dot, brighter while someone talks.
fn live_dot(talking: bool, cx: &App) -> Div {
    let t = Tokens::get(cx);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(14.))
        .rounded_full()
        .bg(t.online.opacity(if talking { 0.32 } else { 0.16 }))
        .child(div().size(px(6.)).rounded_full().bg(t.online))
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
