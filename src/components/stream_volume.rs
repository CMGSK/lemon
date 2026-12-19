//! Each stream keeps its own volume, so the slider follows whichever is
//! watched.

use gpui_kit::assets::IconName;
use gpui_kit::base::{
    Slider as BaseSlider, SliderIndicator, SliderThumb, SliderTrack,
    slider::{SliderEvent, SliderState},
};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::design::surface::{Tip as _, plain_button};
use crate::design::tokens::{Radius, Tokens};
use crate::voice::VoiceCall;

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
        let t = Tokens::get(cx);
        let mono = cx.theme().mono_font_family.clone();
        let (hover, ink, muted_ink, faint, well, danger) =
            (t.hover, t.ink, t.ink_muted, t.ink_faint, t.well, t.danger);
        let silent = audio.muted || audio.volume == 0;
        let display_percent = if audio.muted { 0 } else { audio.volume };
        let fraction = f32::from(display_percent) / 100.0;
        let fill = if audio.muted { faint } else { t.accent };
        let thumb_bg = if t.is_dark() { white() } else { t.ink };
        let pill_r = px(999.);

        let mute_btn = plain_button(
            "stream-mute",
            if silent {
                IconName::VolumeX
            } else {
                IconName::Volume2
            },
            cx,
        )
        .size(px(36.))
        .rounded(t.radius(Radius::Control))
        .map(|btn| {
            if audio.muted {
                btn.bg(danger.opacity(0.16))
                    .text_color(danger)
                    .hover(move |s| s.bg(danger.opacity(0.24)))
            } else {
                btn.bg(well).hover(move |s| s.bg(hover).text_color(ink))
            }
        })
        .tip(if audio.muted {
            "Unmute stream"
        } else {
            "Mute stream"
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.call.update(cx, |call, cx| call.toggle_stream_mute(cx));
        }));

        let slider = BaseSlider::new(&self.slider)
            .accessibility_label("Stream volume")
            .flex()
            .items_center()
            .w(px(124.))
            .px(px(6.))
            .child(
                SliderTrack::new(&self.slider)
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .w_full()
                    .cursor_pointer()
                    .child(
                        SliderIndicator::new(&self.slider)
                            .relative()
                            .w_full()
                            .h(px(4.))
                            .rounded(pill_r)
                            .bg(ink.opacity(0.14))
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left_0()
                                    .w(relative(fraction))
                                    .rounded(pill_r)
                                    .bg(fill),
                            )
                            .child(
                                SliderThumb::new(&self.slider)
                                    .absolute()
                                    .top(px(-4.))
                                    .left(relative(fraction))
                                    .ml(px(-6.))
                                    .size(px(12.))
                                    .rounded(pill_r)
                                    .bg(thumb_bg)
                                    .shadow(t.capsule_shadow()),
                            ),
                    ),
            );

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
            .child(mute_btn)
            .child(slider)
            .child(
                div()
                    .w(px(34.))
                    .text_right()
                    .text_size(px(11.5))
                    .font_family(mono)
                    .text_color(if audio.muted { faint } else { muted_ink })
                    .child(format!("{display_percent}%")),
            )
            .into_any_element()
    }
}
