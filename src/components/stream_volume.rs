//! Each stream keeps its own volume, so the slider follows whichever is
//! watched.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    slider::{Slider, SliderEvent, SliderState},
};
use gpui_kit::*;

use crate::voice::VoiceCall;

pub struct StreamVolume {
    call: Entity<VoiceCall>,
    slider: Entity<SliderState>,
    _subscriptions: [Subscription; 2],
}

impl StreamVolume {
    pub fn new(call: Entity<VoiceCall>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(100.)
        });
        let subscriptions = [
            cx.subscribe(&slider, |this, _, event: &SliderEvent, cx| {
                let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                let volume = value.end().round().clamp(0., 100.) as u8;
                this.call
                    .update(cx, |call, cx| call.set_stream_volume(volume, cx));
            }),
            cx.observe_in(&call, window, |this, call, window, cx| {
                let Some(audio) = call.read(cx).stream_audio() else {
                    return;
                };
                let volume = f32::from(audio.volume);
                if this.slider.read(cx).value().end() != volume {
                    this.slider
                        .update(cx, |slider, cx| slider.set_value(volume, window, cx));
                }
            }),
        ];
        Self {
            call,
            slider,
            _subscriptions: subscriptions,
        }
    }
}

impl Render for StreamVolume {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(audio) = self.call.read(cx).stream_audio() else {
            return div().into_any_element();
        };
        let silent = audio.muted || audio.volume == 0;
        h_flex()
            .gap_2()
            .child(
                Button::new("stream-mute")
                    .ghost()
                    .icon(if silent {
                        IconName::VolumeX
                    } else {
                        IconName::Volume2
                    })
                    .tooltip(if audio.muted {
                        "Unmute stream"
                    } else {
                        "Mute stream"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.call.update(cx, |call, cx| call.toggle_stream_mute(cx));
                    })),
            )
            .child(div().w_24().child(Slider::new(&self.slider)))
            .into_any_element()
    }
}
