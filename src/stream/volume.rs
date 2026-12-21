use gpui_kit::assets::IconName;
use gpui_kit::base::slider::{SliderEvent, SliderState};
use gpui_kit::component::h_flex;
use gpui_kit::*;

use crate::call::VoiceCall;
use lemon_components::button::IconButton;
use lemon_components::control::Tone;
use lemon_components::slider::{readout, slider};

const WHEEL_STEP: i16 = 5;

pub struct StreamVolume {
    call: Entity<VoiceCall>,
    slider: Entity<SliderState>,
    _subscriptions: [Subscription; 2],
}

impl StreamVolume {
    pub fn new(call: Entity<VoiceCall>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let audio_state = call.read(cx).stream_audio_state().clone();
        let initial = audio_state
            .read(cx)
            .get()
            .map_or(100., |audio| f32::from(audio.volume));
        let slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(initial)
        });
        let subscriptions = [
            cx.subscribe(&slider, |this, _, event: &SliderEvent, cx| {
                let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                let volume = value.end().round().clamp(0., 100.) as u8;
                this.call.update(cx, |call, cx| {
                    if volume > 0 && call.stream_audio().is_some_and(|audio| audio.muted) {
                        call.toggle_stream_mute(cx);
                    }
                    call.set_stream_volume(volume, cx);
                });
            }),
            cx.observe_in(&audio_state, window, |this, audio_state, window, cx| {
                let Some(audio) = audio_state.read(cx).get() else {
                    cx.notify();
                    return;
                };
                let volume = f32::from(audio.volume);
                if this.slider.read(cx).value().end() != volume {
                    this.slider
                        .update(cx, |slider, cx| slider.set_value(volume, window, cx));
                }
                cx.notify();
            }),
        ];
        Self {
            call,
            slider,
            _subscriptions: subscriptions,
        }
    }

    fn adjust_by(&mut self, delta: i16, window: &mut Window, cx: &mut Context<Self>) {
        let Some(audio) = self.call.read(cx).stream_audio() else {
            return;
        };
        let base = if audio.muted {
            0
        } else {
            i16::from(audio.volume)
        };
        let next = (base + delta).clamp(0, 100) as u8;
        self.call.update(cx, |call, cx| {
            if next > 0 && audio.muted {
                call.toggle_stream_mute(cx);
            }
            call.set_stream_volume(next, cx);
        });
        self.slider.update(cx, |slider, cx| {
            slider.set_value(f32::from(next), window, cx)
        });
    }
}

impl Render for StreamVolume {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(audio) = self.call.read(cx).stream_audio() else {
            return div().into_any_element();
        };
        let silent = audio.muted || audio.volume == 0;
        let percent = if audio.muted { 0 } else { audio.volume };
        let mute = IconButton::new(
            "stream-mute",
            if silent {
                IconName::VolumeX
            } else {
                IconName::Volume2
            },
            if audio.muted {
                "Unmute stream"
            } else {
                "Mute stream"
            },
        )
        .tile()
        .large()
        .tone(Tone::Danger)
        .toggled(audio.muted)
        .on_click(cx.listener(|this, _, _, cx| {
            this.call.update(cx, |call, cx| call.toggle_stream_mute(cx));
        }));

        h_flex()
            .id("stream-volume")
            .items_center()
            .gap(px(8.))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                let delta = match event.delta {
                    ScrollDelta::Lines(p) if p.y != 0. => {
                        if p.y > 0. {
                            WHEEL_STEP
                        } else {
                            -WHEEL_STEP
                        }
                    }
                    ScrollDelta::Pixels(p) if p.y != px(0.) => {
                        if p.y > px(0.) {
                            WHEEL_STEP
                        } else {
                            -WHEEL_STEP
                        }
                    }
                    _ => return,
                };
                this.adjust_by(delta, window, cx);
                cx.stop_propagation();
            }))
            .child(mute)
            .child(
                div()
                    .w(px(124.))
                    .px(px(6.))
                    .child(slider(&self.slider, "Stream volume")),
            )
            .child(readout(format!("{percent}%"), cx))
            .into_any_element()
    }
}
