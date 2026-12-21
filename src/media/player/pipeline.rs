use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context as _, Result};
use futures::channel::mpsc::UnboundedSender;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

use super::frame::{Frame, FrameSlot};
use super::state::{Event, Playback, Progress};

const ELEMENTS: [&str; 4] = ["playbin", "appsink", "videoconvert", "videoscale"];

pub enum Signal {
    Opened {
        result: Result<Pipeline>,
        size: (u32, u32),
    },
    Frame,
    Settled,
    NeedsCpu,
    Event(Event),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioOut {
    Speakers,
    Discard,
}

pub struct Options {
    pub playback: Playback,
    pub size: (u32, u32),
    pub audio: AudioOut,
}

pub struct Pipeline {
    playbin: gst::Element,
    sink: gst_app::AppSink,
    duration: OnceLock<Duration>,
    on_gpu: bool,
}

pub fn available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| match gst::init() {
        Ok(()) => {
            let missing: Vec<_> = ELEMENTS
                .into_iter()
                .filter(|name| gst::ElementFactory::find(name).is_none())
                .collect();
            if !missing.is_empty() {
                eprintln!("media player: missing GStreamer elements {missing:?}");
            }
            missing.is_empty()
        }
        Err(error) => {
            eprintln!("media player: GStreamer unavailable: {error}");
            false
        }
    })
}

impl Pipeline {
    pub fn open(
        uri: &str,
        options: &Options,
        gpu: bool,
        frames: Arc<FrameSlot>,
        signals: UnboundedSender<Signal>,
    ) -> Result<Self> {
        anyhow::ensure!(available(), "GStreamer is unavailable");
        let playbin = gst::ElementFactory::make("playbin")
            .property("uri", uri)
            .build()
            .context("playbin")?;
        let (video, sink, on_gpu) = video_sink(options.size, gpu, frames, signals.clone())?;
        playbin.set_property("video-sink", video);
        // `native-video` skips the slow CPU converter; `download` keeps the clip for loops.
        let flags = match options.playback {
            Playback::Loop => "video+native-video+download",
            Playback::Watch => "video+audio+soft-volume+native-video+download",
        };
        playbin.set_property_from_str("flags", flags);
        if options.playback == Playback::Watch && options.audio == AudioOut::Discard {
            let audio = gst::ElementFactory::make("fakeaudiosink")
                .build()
                .context("fakeaudiosink")?;
            playbin.set_property("audio-sink", audio);
        }
        watch_bus(&playbin, on_gpu, signals)?;
        playbin
            .set_state(gst::State::Playing)
            .context("start playback")?;
        Ok(Self {
            playbin,
            sink,
            duration: OnceLock::new(),
            on_gpu,
        })
    }

    pub fn on_gpu(&self) -> bool {
        self.on_gpu
    }

    pub fn run(&self) {
        self.set_state(gst::State::Playing);
    }

    pub fn hold(&self) {
        self.set_state(gst::State::Paused);
    }

    pub fn seek(&self, position: Duration) -> bool {
        let position = gst::ClockTime::from_nseconds(position.as_nanos() as u64);
        let flags = gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE;
        match self.playbin.seek_simple(flags, position) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("media player: seek: {error}");
                false
            }
        }
    }

    pub fn set_gain(&self, gain: f64) {
        self.playbin.set_property("volume", gain);
    }

    pub fn set_size(&self, size: (u32, u32)) {
        self.sink.set_caps(Some(&frame_caps(size)));
        if let Some(pad) = self.sink.static_pad("sink") {
            pad.push_event(gst::event::Reconfigure::new());
        }
    }

    pub fn progress(&self) -> Progress {
        let time =
            |time: Option<gst::ClockTime>| time.map(|time| Duration::from_nanos(time.nseconds()));
        let duration = match self.duration.get() {
            Some(duration) => Some(*duration),
            None => time(self.playbin.query_duration())
                .map(|duration| *self.duration.get_or_init(|| duration)),
        };
        Progress {
            position: time(self.playbin.query_position()).unwrap_or_default(),
            duration,
        }
    }

    fn set_state(&self, state: gst::State) {
        if let Err(error) = self.playbin.set_state(state) {
            eprintln!("media player: set {state:?}: {error}");
        }
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        if let Some(bus) = self.playbin.bus() {
            bus.unset_sync_handler();
        }
        self.sink
            .set_callbacks(gst_app::AppSinkCallbacks::builder().build());
        let playbin = self.playbin.clone();
        crate::runtime::RUNTIME.spawn_blocking(move || {
            let _ = playbin.set_state(gst::State::Null);
        });
    }
}

fn va_postproc_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        if std::env::var_os("LK_DISABLE_VAAPI_DECODER").is_some() {
            return false;
        }
        let Ok(vpp) = gst::ElementFactory::make("vapostproc").build() else {
            return false;
        };
        let ok = vpp.set_state(gst::State::Ready).is_ok();
        let _ = vpp.set_state(gst::State::Null);
        ok
    })
}

fn video_sink(
    (width, height): (u32, u32),
    gpu: bool,
    frames: Arc<FrameSlot>,
    signals: UnboundedSender<Signal>,
) -> Result<(gst::Element, gst_app::AppSink, bool)> {
    let appsink = gst_app::AppSink::builder()
        .caps(&frame_caps((width, height)))
        .max_buffers(1)
        .drop(true)
        .build();
    let hand_over = move |sample: gst::Sample| {
        let frame = frame(&sample).ok_or(gst::FlowError::Error)?;
        if frames.put(frame) {
            let _ = signals.unbounded_send(Signal::Frame);
        }
        Ok(gst::FlowSuccess::Ok)
    };
    let preroll = hand_over.clone();
    appsink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_sample(move |sink| hand_over(sink.pull_sample().map_err(|_| gst::FlowError::Eos)?))
            .new_preroll(move |sink| preroll(sink.pull_preroll().map_err(|_| gst::FlowError::Eos)?))
            .build(),
    );
    let bin = gst::Bin::new();
    if gpu
        && va_postproc_available()
        && let Ok(vpp) = gst::ElementFactory::make("vapostproc").build()
    {
        bin.add_many([&vpp, appsink.upcast_ref()])?;
        gst::Element::link_many([&vpp, appsink.upcast_ref()])?;
        let pad = vpp.static_pad("sink").context("vapostproc sink pad")?;
        bin.add_pad(&gst::GhostPad::with_target(&pad)?)?;
        return Ok((bin.upcast(), appsink, true));
    }
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 4)) as u32;
    let scale = gst::ElementFactory::make("videoscale")
        .property("n-threads", threads)
        .build()?;
    let convert = gst::ElementFactory::make("videoconvert")
        .property("n-threads", threads)
        .build()?;
    bin.add_many([&scale, &convert, appsink.upcast_ref()])?;
    gst::Element::link_many([&scale, &convert, appsink.upcast_ref()])?;
    let pad = scale.static_pad("sink").context("videoscale sink pad")?;
    bin.add_pad(&gst::GhostPad::with_target(&pad)?)?;
    Ok((bin.upcast(), appsink, false))
}

fn frame_caps((width, height): (u32, u32)) -> gst::Caps {
    gst_video::VideoCapsBuilder::new()
        .format(gst_video::VideoFormat::Bgra)
        .width(width as i32)
        .height(height as i32)
        .pixel_aspect_ratio(gst::Fraction::new(1, 1))
        .build()
}

fn frame(sample: &gst::Sample) -> Option<Frame> {
    let info = gst_video::VideoInfo::from_caps(sample.caps()?).ok()?;
    let buffer = sample.buffer_owned()?;
    let frame = gst_video::VideoFrame::from_buffer_readable(buffer, &info).ok()?;
    Some(Frame::new(frame))
}

fn watch_bus(playbin: &gst::Element, on_gpu: bool, signals: UnboundedSender<Signal>) -> Result<()> {
    let bus = playbin.bus().context("playbin bus")?;
    bus.set_sync_handler(move |_, message| {
        use gst::MessageView;
        let event = match message.view() {
            MessageView::Error(error) if on_gpu && not_negotiated(error) => {
                let _ = signals.unbounded_send(Signal::NeedsCpu);
                None
            }
            MessageView::Error(error) => {
                eprintln!(
                    "media player: {} ({:?})",
                    error.error(),
                    error.debug().unwrap_or_default()
                );
                Some(Event::Failed(error.error().to_string().into()))
            }
            MessageView::AsyncDone(_) => {
                let _ = signals.unbounded_send(Signal::Settled);
                None
            }
            MessageView::Eos(_) => Some(Event::Ended),
            MessageView::Buffering(buffering) => {
                Some(Event::Buffering(buffering.percent().clamp(0, 100) as u8))
            }
            MessageView::StateChanged(change)
                if change.current() == gst::State::Playing
                    && message.src().is_some_and(|src| src.is::<gst::Pipeline>()) =>
            {
                Some(Event::Started)
            }
            _ => None,
        };
        if let Some(event) = event {
            let _ = signals.unbounded_send(Signal::Event(event));
        }
        gst::BusSyncReply::Drop
    });
    Ok(())
}

fn not_negotiated(error: &gst::message::Error) -> bool {
    error.error().matches(gst::StreamError::Failed)
        && error
            .debug()
            .is_some_and(|debug| debug.contains("not-negotiated"))
}
