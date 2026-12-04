use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use futures::StreamExt as _;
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
use livekit::prelude::ParticipantIdentity;

use crate::api::{ChannelId, Gateway, GuildId, Session, UserId, VoiceServer, VoiceSession};
use crate::components::channel_list::ChannelSelected;
use crate::components::stream_stats::{self, ShownRate};
use crate::runtime::spawn_request;
use crate::voice::stats::StreamStats;
use crate::voice::{Frame, LiveStream, Microphone, VoiceCall, VoiceEvent};

/// A voice channel joined with the mic, where screen shares can be watched.
/// Dropping the view leaves the channel.
pub struct VoiceView {
    session: Session,
    channel: ChannelSelected,
    voice: VoiceSession,
    state: State,
    /// `None` while the name is loading or when it failed to load.
    names: HashMap<UserId, Option<SharedString>>,
    /// Kept while switching streams.
    show_stats: bool,
}

enum State {
    Joining,
    Live {
        call: VoiceCall,
        streams: Vec<LiveStream>,
        watching: Option<Watching>,
        _events: Task<()>,
        _frames: Task<()>,
    },
    Failed(SharedString),
}

/// The Leave button was pressed.
pub struct LeftVoice;

impl EventEmitter<LeftVoice> for VoiceView {}

struct Watching {
    streamer: ParticipantIdentity,
    frame: Option<Arc<RenderImage>>,
    stats: Option<Box<StreamStats>>,
    shown: ShownRate,
}

impl Watching {
    fn new(streamer: ParticipantIdentity) -> Self {
        Self {
            streamer,
            frame: None,
            stats: None,
            shown: ShownRate::default(),
        }
    }
}

impl VoiceView {
    pub fn new(
        session: Session,
        gateway: &Gateway,
        guild: GuildId,
        channel: &ChannelSelected,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this, cx| {
            if let Some(frame) = this.take_frame() {
                cx.drop_image(frame, None);
            }
        })
        .detach();
        Self {
            session,
            voice: gateway.join_voice(guild, channel.id.clone()),
            channel: channel.clone(),
            state: State::Joining,
            names: HashMap::new(),
            show_stats: false,
        }
    }

    pub fn channel_id(&self) -> &ChannelId {
        &self.channel.id
    }

    /// Only a join the server turned down fails the view. A refused update,
    /// such as watching a stream, leaves the call as it is.
    pub fn refused(
        &mut self,
        code: &str,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        eprintln!("voice: refused ({code}): {message}");
        if matches!(self.state, State::Joining) {
            self.set_state(State::Failed(message.to_owned().into()), window, cx);
        }
    }

    /// Each voice server update means the room moved, so the call starts over.
    pub fn connect(&mut self, server: VoiceServer, window: &mut Window, cx: &mut Context<Self>) {
        if server
            .channel_id
            .as_ref()
            .is_some_and(|channel| *channel != self.channel.id)
        {
            return;
        }
        let (call, mut events, mut frames) = VoiceCall::connect(&server, Microphone::Publish);
        let events = cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                if this
                    .update_in(cx, |this, window, cx| this.apply(event, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let frames = cx.spawn_in(window, async move |this, cx| {
            while frames.changed().await.is_ok() {
                let frame = frames.borrow_and_update().clone();
                if this
                    .update_in(cx, |this, window, cx| this.show(frame, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.set_state(
            State::Live {
                call,
                streams: Vec::new(),
                watching: None,
                _events: events,
                _frames: frames,
            },
            window,
            cx,
        );
    }

    fn apply(&mut self, event: VoiceEvent, window: &mut Window, cx: &mut Context<Self>) {
        let State::Live {
            streams, watching, ..
        } = &mut self.state
        else {
            return;
        };
        match event {
            VoiceEvent::StreamStarted(stream) => {
                if streams
                    .iter()
                    .any(|known| known.streamer == stream.streamer)
                {
                    return;
                }
                let user = stream.user_id.clone();
                streams.push(stream);
                self.load_name(user, window, cx);
            }
            VoiceEvent::StreamEnded(streamer) => {
                streams.retain(|stream| stream.streamer != streamer);
                if self.watched() == Some(&streamer) {
                    self.watch(None, window, cx);
                }
            }
            VoiceEvent::Stats(streamer, stats) => {
                // Stats of a stream watched before are stale.
                let Some(watching) = watching.as_mut().filter(|w| w.streamer == streamer) else {
                    return;
                };
                watching.shown.sample(Instant::now());
                watching.stats = Some(stats);
            }
            VoiceEvent::Disconnected(reason) => {
                self.set_state(
                    State::Failed(format!("Disconnected: {reason}").into()),
                    window,
                    cx,
                );
            }
        }
        cx.notify();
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

    fn watched(&self) -> Option<&ParticipantIdentity> {
        match &self.state {
            State::Live {
                watching: Some(watching),
                ..
            } => Some(&watching.streamer),
            _ => None,
        }
    }

    fn watch(
        &mut self,
        streamer: Option<ParticipantIdentity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let State::Live {
            call,
            streams,
            watching,
            ..
        } = &mut self.state
        else {
            return;
        };
        let connection = streamer.as_ref().and_then(|streamer| {
            streams
                .iter()
                .find(|stream| stream.streamer == *streamer)
                .map(|stream| stream.connection_id.as_str())
        });
        self.voice.watch(connection);
        call.watch(streamer.clone());
        let previous = std::mem::replace(watching, streamer.map(Watching::new));
        if let Some(frame) = previous.and_then(|watching| watching.frame) {
            cx.drop_image(frame, Some(window));
        }
        cx.notify();
    }

    fn show(&mut self, frame: Option<Frame>, window: &mut Window, cx: &mut Context<Self>) {
        let State::Live {
            watching: Some(watching),
            ..
        } = &mut self.state
        else {
            return;
        };
        let image = match frame {
            Some(frame) if frame.streamer == watching.streamer => {
                watching.shown.count();
                Some(frame.image)
            }
            Some(_) => return,
            // The stream is gone for now, so its stats are stale.
            None => {
                watching.stats = None;
                None
            }
        };
        if let Some(previous) = std::mem::replace(&mut watching.frame, image) {
            cx.drop_image(previous, Some(window));
        }
        cx.notify();
    }

    fn set_state(&mut self, state: State, window: &mut Window, cx: &mut Context<Self>) {
        if self.watched().is_some() {
            self.voice.watch(None);
        }
        if let Some(frame) = self.take_frame() {
            cx.drop_image(frame, Some(window));
        }
        self.state = state;
        cx.notify();
    }

    fn take_frame(&mut self) -> Option<Arc<RenderImage>> {
        match &mut self.state {
            State::Live {
                watching: Some(watching),
                ..
            } => watching.frame.take(),
            _ => None,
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
        cx: &mut Context<Self>,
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
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.watch(streamer.clone(), window, cx)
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
        cx: &mut Context<Self>,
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let header = h_flex()
            .h_12()
            .flex_none()
            .px_4()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(Icon::new(IconName::Volume2).text_color(muted))
            .child(div().font_semibold().child(self.channel.name.clone()))
            .child(div().flex_1())
            .child(
                Button::new("leave-voice")
                    .danger()
                    .small()
                    .icon(IconName::PhoneOff)
                    .label("Leave")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(LeftVoice))),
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
        let body = match &self.state {
            State::Joining => centered(
                h_flex()
                    .gap_2()
                    .text_color(muted)
                    .child(Spinner::new())
                    .child("Joining…")
                    .into_any_element(),
            ),
            State::Failed(error) => centered(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone())
                    .into_any_element(),
            ),
            State::Live {
                streams, watching, ..
            } => self.render_live(streams, watching.as_ref(), cx),
        };

        v_flex()
            .size_full()
            .min_w_0()
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
    }
}
