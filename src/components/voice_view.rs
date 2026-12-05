use std::collections::HashMap;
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
use gpui_kit::*;

use crate::api::{Session, UserId};
use crate::components::mute_buttons::MuteButtons;
use crate::components::stream_stats;
use crate::runtime::spawn_request;
use crate::voice::{CallEvent, CallState, LiveStream, VoiceCall, Watching};

/// Shows a voice call: who is sharing their screen, the stream being watched,
/// and a button to leave.
pub struct VoiceView {
    session: Session,
    call: Entity<VoiceCall>,
    /// `None` while the name is loading or when it failed to load.
    names: HashMap<UserId, Option<SharedString>>,
    /// Kept while switching streams.
    show_stats: bool,
    /// The frame drawn last, which the window keeps in its sprite atlas until
    /// it is dropped.
    drawn: Option<Arc<RenderImage>>,
    _subscriptions: [Subscription; 2],
}

impl VoiceView {
    pub fn new(
        session: Session,
        call: Entity<VoiceCall>,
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
            cx.subscribe_in(&call, window, |this, _, event: &CallEvent, window, cx| {
                if let CallEvent::StreamStarted(user) = event {
                    this.load_name(user.clone(), window, cx);
                }
            }),
        ];
        Self {
            session,
            call,
            names: HashMap::new(),
            show_stats: false,
            drawn: None,
            _subscriptions: subscriptions,
        }
    }

    fn load_name(&mut self, user: UserId, window: &mut Window, cx: &mut Context<Self>) {
        if self.names.contains_key(&user) {
            return;
        }
        self.names.insert(user.clone(), None);
        let session = self.session.clone();
        spawn_request(
            window,
            cx,
            async move { session.user(&user).await },
            |this, result, _, cx| {
                if let Ok(user) = result {
                    let name = user.display_name().to_owned().into();
                    this.names.insert(user.id, Some(name));
                    cx.notify();
                }
            },
        )
        .detach();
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

    fn streamer_name(&self, user: &UserId) -> SharedString {
        match self.names.get(user) {
            Some(Some(name)) => name.clone(),
            _ => user.as_str().to_owned().into(),
        }
    }

    fn render_live(
        &self,
        streams: &[LiveStream],
        watching: Option<&Watching>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let streamers = if streams.is_empty() {
            div()
                .text_sm()
                .text_color(muted)
                .child("No one is sharing their screen.")
                .into_any_element()
        } else {
            h_flex()
                .flex_wrap()
                .gap_2()
                .children(streams.iter().enumerate().map(|(index, stream)| {
                    let selected = watching.is_some_and(|w| w.streamer == stream.streamer);
                    let streamer = (!selected).then(|| stream.streamer.clone());
                    Button::new(("stream", index))
                        .ghost()
                        .small()
                        .icon(IconName::ScreenShare)
                        .label(self.streamer_name(&stream.user_id))
                        .selected(selected)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let streamer = streamer.clone();
                            this.call.update(cx, |call, cx| call.watch(streamer, cx));
                        }))
                }))
                .into_any_element()
        };
        let screen = match watching {
            Some(watching) => self.render_watching(streams, watching, cx),
            None if streams.is_empty() => div().into_any_element(),
            None => div()
                .text_color(muted)
                .child("Pick a stream to watch.")
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .child(
                div()
                    .flex_none()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(streamers),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .items_center()
                    .justify_center()
                    .child(screen),
            )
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
        let panel = self.show_stats.then(|| {
            let streamer = streams
                .iter()
                .find(|stream| stream.streamer == watching.streamer)
                .map(|stream| self.streamer_name(&stream.user_id))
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
        div()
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
                div()
                    .absolute()
                    .top_2()
                    .right_2()
                    .rounded_md()
                    .bg(cx.theme().background.opacity(0.8))
                    .child(toggle),
            )
            .children(panel)
            .into_any_element()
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
            .child(div().font_semibold().child(call.name().clone()))
            .child(div().flex_1())
            .child(MuteButtons::new(self.call.clone()))
            .child(
                Button::new("leave-voice")
                    .danger()
                    .small()
                    .icon(IconName::PhoneOff)
                    .label("Leave")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.call.update(cx, |call, cx| call.leave(cx));
                    })),
            );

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
            CallState::Live(live) => self.render_live(live.streams(), live.watching(), cx),
        };

        v_flex()
            .size_full()
            .min_w_0()
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
    }
}
