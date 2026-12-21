use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::call::{CallState, VoiceCall};
use crate::settings::AppSettings;
use crate::stream::share_split::{Place, share_split};
use lemon_components::button::IconButton;
use lemon_components::control::{Tone, clickable};
use lemon_components::waveform::Waveform;
use lemon_theme::surface::Tip as _;
use lemon_theme::tokens::{Radius, TextSize, Tokens};
use lemon_voice::{NoiseSuppression, denoise};

pub struct VoicePanel {
    call: Entity<VoiceCall>,
    guild: SharedString,
    clock: Entity<CallClock>,
    waveform: Entity<Waveform>,
    suppress: NoiseSuppression,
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
            .text_size(TextSize::Micro)
            .text_color(Tokens::get(cx).ink_faint)
            .child(clock(self.joined.elapsed()))
            .into_any_element()
    }
}

pub struct ShowCall;

impl EventEmitter<ShowCall> for VoicePanel {}

impl VoicePanel {
    pub fn new(call: Entity<VoiceCall>, guild: SharedString, cx: &mut Context<Self>) -> Self {
        let clock = cx.new(|cx| CallClock::new(call.clone(), cx));
        let waveform = cx.new(|_| Waveform::new(5, 14., "voice-panel-wave"));
        let speaking = call.read(cx).speaking_state().clone();
        let subscriptions = [
            cx.observe(&call, |this, _, cx| {
                this.sync_waveform(cx);
                cx.notify();
            }),
            cx.observe(&speaking, |this, _, cx| {
                this.sync_waveform(cx);
            }),
            cx.observe_global::<AppSettings>(|this, cx| {
                let now = AppSettings::get(cx).audio.noise_suppression;
                if now != this.suppress {
                    this.suppress = now;
                    cx.notify();
                }
            }),
        ];
        let this = Self {
            suppress: AppSettings::get(cx).audio.noise_suppression,
            call,
            guild,
            clock,
            waveform,
            _subscriptions: subscriptions,
        };
        this.sync_waveform(cx);
        this
    }

    fn sync_waveform(&self, cx: &mut Context<Self>) {
        let state = self.call.read(cx);
        let speaking = state.speaking_state().read(cx);
        let talking = !state.muted()
            && state
                .connected_connection_id()
                .is_some_and(|me| speaking.contains(me));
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
        let live = matches!(state.state(), CallState::Live(_));
        let detail = match state.state() {
            CallState::Failed(error) => error.clone(),
            _ => format!("{} / {}", state.name(), self.guild).into(),
        };
        let sharing = match state.state() {
            CallState::Live(live) => Some(live.sharing()),
            _ => None,
        };
        let suppress_mode = self.suppress;
        let hover = t.hover;
        let leave = self.call.clone();

        let badge = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(32.))
            .rounded(t.radius(Radius::Control))
            .bg(color.opacity(0.16))
            .text_color(color)
            .map(|badge| match live {
                true => badge.child(self.waveform.clone()),
                false => badge.child(Icon::new(icon).size(px(16.))),
            });

        let place = div()
            .id("show-call")
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(10.))
            .p(px(4.))
            .rounded(t.radius(Radius::Control))
            .hover(move |s| s.bg(hover))
            .tip("Show call")
            .child(badge)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(TextSize::Body)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(color)
                                    .child(title),
                            )
                            .child(div().flex_none().child(self.clock.clone())),
                    )
                    .child(
                        div()
                            .text_size(TextSize::Caption)
                            .text_color(t.ink_faint)
                            .truncate()
                            .child(detail),
                    ),
            );
        let show = cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ShowCall));
        let place = clickable(place, "Show call", cx, show);

        let header = div().flex().items_center().gap(px(4.)).child(place).child(
            IconButton::new("hang-up", IconName::PhoneOff, "Disconnect")
                .tone(Tone::Danger)
                .on_click(move |_, _, cx| leave.update(cx, |call, cx| call.leave(cx))),
        );

        let actions = div()
            .flex()
            .gap(px(6.))
            .child(
                IconButton::new(
                    "noise-suppression",
                    IconName::AudioWaveform,
                    match suppress_mode {
                        NoiseSuppression::Off => "Noise suppression off",
                        NoiseSuppression::Natural => "Noise suppression: Natural",
                        NoiseSuppression::Strong => "Noise suppression: Strong",
                    },
                )
                .tile()
                .fill()
                .tone(Tone::Online)
                .toggled(suppress_mode.is_on())
                .on_click(cx.listener(move |_, _, _, cx| {
                    let next = denoise::toggled_mode(suppress_mode);
                    AppSettings::update(cx, |settings| {
                        settings.audio.noise_suppression = next;
                    });
                })),
            )
            .child(share_split(&self.call, sharing, Place::Dock, cx));

        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(6.))
            .pb(px(8.))
            .child(header)
            .child(div().px(px(4.)).child(actions))
    }
}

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
