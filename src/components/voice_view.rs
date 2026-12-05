use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::base::Selectable as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    spinner::Spinner,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::call_controls;
use crate::components::stream_stats;
use crate::components::stream_volume::StreamVolume;
use crate::components::voice_member_card::{self, VoiceMemberCard};
use crate::components::voice_members::VoiceMembers;
use crate::voice::{CallState, LiveStream, VoiceCall, Watching};

const TILE_GAP: f32 = 12.;

/// How many columns of tiles, and how wide, fit `count` tiles in `area` at
/// their largest. Ties go to fewer columns.
fn tile_layout(count: usize, area: Size<Pixels>) -> (usize, f32) {
    let (width, height) = (f32::from(area.width), f32::from(area.height));
    let mut best = (1, 0.);
    for columns in 1..=count {
        let rows = count.div_ceil(columns);
        let by_width = (width - TILE_GAP * (columns - 1) as f32) / columns as f32;
        let by_height =
            (height - TILE_GAP * (rows - 1) as f32) / rows as f32 * voice_member_card::ASPECT_RATIO;
        let tile = by_width.min(by_height).max(0.);
        if tile > best.1 {
            best = (columns, tile);
        }
    }
    best
}

/// Shows a voice call: who is in it, who is sharing their screen, the stream
/// being watched, and the controls for our mic, sound, share and leaving.
pub struct VoiceView {
    call: Entity<VoiceCall>,
    voice: Entity<VoiceMembers>,
    stream_volume: Entity<StreamVolume>,
    /// Kept while switching streams.
    show_stats: bool,
    /// Where the member cards go, as laid out last frame.
    members_area: Option<Size<Pixels>>,
    /// The frame drawn last, which the window keeps in its sprite atlas until
    /// it is dropped.
    drawn: Option<Arc<RenderImage>>,
    _subscriptions: [Subscription; 2],
}

impl VoiceView {
    pub fn new(
        call: Entity<VoiceCall>,
        voice: Entity<VoiceMembers>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this, cx| {
            if let Some(frame) = this.drawn.take() {
                cx.drop_image(frame, None);
            }
        })
        .detach();
        let subscriptions = [
            cx.observe(&call, |_, _, cx| cx.notify()),
            cx.observe(&voice, |_, _, cx| cx.notify()),
        ];
        Self {
            stream_volume: cx.new(|cx| StreamVolume::new(call.clone(), window, cx)),
            call,
            voice,
            show_stats: false,
            members_area: None,
            drawn: None,
            _subscriptions: subscriptions,
        }
    }

    /// Drops the frame drawn before once the call has a newer one.
    fn swap_drawn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let frame = match self.call.read(cx).state() {
            CallState::Live(live) => live.watching().and_then(|w| w.frame.clone()),
            _ => None,
        };
        let same = match (&frame, &self.drawn) {
            (Some(frame), Some(drawn)) => Arc::ptr_eq(frame, drawn),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if let Some(previous) = std::mem::replace(&mut self.drawn, frame) {
            cx.drop_image(previous, Some(window));
        }
    }

    fn member_name(&self, connection_id: &str, cx: &App) -> Option<SharedString> {
        let channel = self.call.read(cx).channel_id();
        let members = self.voice.read(cx).in_channel(channel);
        members
            .into_iter()
            .find(|member| *member.connection_id == *connection_id)
            .map(|member| member.author.name)
    }

    /// A card for everyone in the call, as large as the pane allows, with a
    /// short last row centered.
    fn render_members(&self, streams: &[LiveStream], cx: &Context<Self>) -> AnyElement {
        let call = self.call.read(cx);
        let members = self.voice.read(cx).in_channel(call.channel_id());
        let view = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, _, cx| {
                view.update(cx, |this, cx| {
                    if this.members_area != Some(bounds.size) {
                        this.members_area = Some(bounds.size);
                        cx.notify();
                    }
                })
                .ok();
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        // The size is only known after the first layout.
        let grid = self.members_area.map(|area| {
            let (columns, width) = tile_layout(members.len(), area);
            let mut cards = members.into_iter().map(|member| {
                let speaking = call.speaking().contains(member.connection_id.as_ref());
                let stream = streams
                    .iter()
                    .find(|stream| *stream.connection_id == *member.connection_id);
                let card =
                    VoiceMemberCard::new(member, speaking).when_some(stream, |card, stream| {
                        let streamer = stream.streamer.clone();
                        card.on_watch(cx.listener(move |this, _, _, cx| {
                            let streamer = Some(streamer.clone());
                            this.call.update(cx, |call, cx| call.watch(streamer, cx));
                        }))
                    });
                div().flex_none().w(px(width)).child(card)
            });
            let rows = std::iter::from_fn(|| {
                let row: Vec<_> = cards.by_ref().take(columns).collect();
                (!row.is_empty()).then(|| h_flex().gap(px(TILE_GAP)).children(row))
            });
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(TILE_GAP))
                .children(rows)
        });
        div()
            .size_full()
            .p_4()
            .child(div().relative().size_full().child(measure).children(grid))
            .into_any_element()
    }

    /// The watched stream with its decoder badge, and the stats for nerds
    /// panel when it is toggled on.
    fn render_watching(
        &self,
        streams: &[LiveStream],
        watching: &Watching,
        cx: &Context<Self>,
    ) -> AnyElement {
        let content = match &watching.frame {
            Some(frame) => img(ImageSource::Render(frame.clone()))
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => Spinner::new().into_any_element(),
        };
        let stats = watching.stats.as_deref();
        let toggle = Button::new("stats-for-nerds-toggle")
            .ghost()
            .xsmall()
            .icon(IconName::ChartColumn)
            .tooltip("Stats for nerds")
            .selected(self.show_stats)
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_stats = !this.show_stats;
                cx.notify();
            }));
        let stop = Button::new("stop-watching")
            .ghost()
            .xsmall()
            .icon(IconName::Close)
            .tooltip("Stop watching")
            .on_click(cx.listener(|this, _, _, cx| {
                this.call.update(cx, |call, cx| call.watch(None, cx));
            }));
        let panel = self.show_stats.then(|| {
            let streamer = streams
                .iter()
                .find(|stream| stream.streamer == watching.streamer)
                .and_then(|stream| self.member_name(&stream.connection_id, cx))
                .unwrap_or_default();
            div()
                .absolute()
                .top_10()
                .right_2()
                .bottom_2()
                .child(stream_stats::panel(
                    stats,
                    watching.shown.fps(),
                    &streamer,
                    cx,
                ))
        });
        let screen = div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(content)
            .child(div().absolute().top_2().left_2().child(stream_stats::badge(
                stats.and_then(|s| s.video.as_ref()),
                cx,
            )))
            .child(
                h_flex()
                    .absolute()
                    .top_2()
                    .right_2()
                    .rounded_md()
                    .bg(cx.theme().background.opacity(0.8))
                    .child(toggle)
                    .child(stop),
            )
            .children(panel);
        div().size_full().p_4().child(screen).into_any_element()
    }
}

impl Render for VoiceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.swap_drawn(window, cx);
        let call = self.call.read(cx);
        let muted = cx.theme().muted_foreground;
        let header = h_flex()
            .h_12()
            .flex_none()
            .px_4()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(Icon::new(IconName::Volume2).text_color(muted))
            .child(div().font_semibold().child(call.name().clone()));

        let centered = |content: AnyElement| {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(content)
                .into_any_element()
        };
        let body = match call.state() {
            CallState::Joining => centered(
                h_flex()
                    .gap_2()
                    .text_color(muted)
                    .child(Spinner::new())
                    .child("Joining…")
                    .into_any_element(),
            ),
            CallState::Failed(error) => centered(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone())
                    .into_any_element(),
            ),
            CallState::Live(live) => match live.watching() {
                Some(watching) => self.render_watching(live.streams(), watching, cx),
                None => self.render_members(live.streams(), cx),
            },
        };

        v_flex()
            .size_full()
            .min_w_0()
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .child(call_controls::bar(&self.call, &self.stream_volume, cx))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Size, px};

    use super::{TILE_GAP, tile_layout};
    use crate::components::voice_member_card::ASPECT_RATIO;

    fn columns(count: usize, width: f32, height: f32) -> usize {
        tile_layout(count, Size::new(px(width), px(height))).0
    }

    #[test]
    fn tall_panes_stack_tiles() {
        assert_eq!(columns(3, 330., 600.), 1);
    }

    #[test]
    fn wide_panes_line_tiles_up() {
        assert_eq!(columns(3, 1040., 200.), 3);
    }

    #[test]
    fn square_panes_wrap_tiles() {
        assert_eq!(columns(3, 640., 380.), 2);
        assert_eq!(columns(4, 1000., 600.), 2);
    }

    #[test]
    fn tiles_never_overflow() {
        let (columns, width) = tile_layout(5, Size::new(px(800.), px(300.)));
        let rows = 5usize.div_ceil(columns) as f32;
        let columns = columns as f32;
        assert!(width * columns + TILE_GAP * (columns - 1.) <= 800.);
        assert!(width / ASPECT_RATIO * rows + TILE_GAP * (rows - 1.) <= 300.);
    }
}
