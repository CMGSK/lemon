mod elements;
mod output;

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use str0m::format::Codec;

use self::elements::Decoder;
use self::output::{InFlight, Output, Submission};
use super::dmabuf::add_video_meta_probe;
use super::keyframe::is_vp9_keyframe;
use crate::frame::{Colorimetry, DmaBufFrame};

pub struct DecodedVideoFrame {
    pub sample: gst::Sample,
    pub width: u32,
    pub height: u32,
    pub colorimetry: Colorimetry,
    pub pts_ns: Option<u64>,
    pub dmabuf: Option<DmaBufFrame>,
    pub decode_time: Duration,
}

pub struct VideoDecoder {
    pipeline: gst::Pipeline,
    appsrc: gst_app::AppSrc,
    implementation: String,
    hardware: bool,
    in_flight: InFlight,
    awaiting_keyframe: bool,
}

impl VideoDecoder {
    #[cfg(test)]
    pub fn new(
        codec: Codec,
        on_frame: impl Fn(DecodedVideoFrame) + Send + Sync + 'static,
    ) -> Result<Self> {
        Self::open(codec, false, on_frame)
    }

    pub fn open(
        codec: Codec,
        software: bool,
        on_frame: impl Fn(DecodedVideoFrame) + Send + Sync + 'static,
    ) -> Result<Self> {
        let cb = Arc::new(on_frame);
        let first = cb.clone();
        let result = Self::build(codec, software, move |f| first(f));
        match result {
            Err(error) if !software => {
                eprintln!("voice: decoder setup failed ({error}), retrying with software");
                Self::build(codec, true, move |f| cb(f))
            }
            result => result,
        }
    }

    fn build(
        codec: Codec,
        software: bool,
        on_frame: impl Fn(DecodedVideoFrame) + Send + Sync + 'static,
    ) -> Result<Self> {
        gst::init()?;
        let kind = Decoder::select(codec, software)?;
        let zero_copy = kind.zero_copy();

        let appsrc = gst_app::AppSrc::builder()
            .name("dec_src")
            .format(gst::Format::Time)
            .is_live(true)
            .do_timestamp(false)
            .caps(&elements::input_caps(codec)?)
            .build();
        let appsink = gst_app::AppSink::builder()
            .name("dec_sink")
            .caps(&elements::output_caps(zero_copy))
            .sync(false)
            .drop(false)
            .max_buffers(2)
            .build();
        if zero_copy {
            add_video_meta_probe(&appsink);
        }

        let in_flight = InFlight::default();
        let mut output = Output::new(zero_copy, in_flight.clone());
        appsink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    if let Some(frame) = output.finish(sample) {
                        on_frame(frame);
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );

        let mut chain: Vec<gst::Element> = vec![appsrc.clone().upcast()];
        chain.extend(elements::parser(codec)?);
        chain.push(kind.element()?);
        if !kind.hardware() {
            chain.push(elements::converter()?);
        }
        chain.push(appsink.upcast());

        let pipeline = gst::Pipeline::new();
        pipeline.add_many(&chain)?;
        gst::Element::link_many(&chain)?;
        pipeline
            .set_state(gst::State::Playing)
            .inspect_err(|_| {
                let _ = pipeline.set_state(gst::State::Null);
            })
            .context("start video decoder pipeline")?;

        Ok(Self {
            pipeline,
            appsrc,
            implementation: kind.implementation(),
            hardware: kind.hardware(),
            in_flight,
            awaiting_keyframe: codec == Codec::Vp9,
        })
    }

    pub fn implementation(&self) -> &str {
        &self.implementation
    }

    pub fn hardware(&self) -> bool {
        self.hardware
    }

    pub fn failed(&self) -> bool {
        self.pipeline
            .bus()
            .and_then(|b| b.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos]))
            .is_some()
    }

    #[cfg(test)]
    pub fn push(&mut self, data: impl AsRef<[u8]> + Send + 'static, pts_ns: u64) -> Result<()> {
        self.push_received(data, pts_ns, Instant::now())
    }

    pub fn push_received(
        &mut self,
        data: impl AsRef<[u8]> + Send + 'static,
        pts_ns: u64,
        received: Instant,
    ) -> Result<()> {
        let bytes = data.as_ref();
        if self.appsrc.current_level_buffers() >= 48
            || self.appsrc.current_level_bytes() + bytes.len() as u64 > 16 * 1024 * 1024
        {
            anyhow::bail!("decoder input backlog");
        }
        if self.awaiting_keyframe {
            if !is_vp9_keyframe(bytes) {
                return Ok(());
            }
            self.awaiting_keyframe = false;
        }
        // Without `MARKER` the parsers hold each frame until the next packet.
        let mut buf = gst::Buffer::from_slice(data);
        {
            let buf_mut = buf.get_mut().unwrap();
            buf_mut.set_pts(gst::ClockTime::from_nseconds(pts_ns));
            buf_mut.set_flags(gst::BufferFlags::MARKER);
        }

        if let Ok(mut queue) = self.in_flight.lock() {
            if queue.len() >= 48 {
                anyhow::bail!("decoder output backlog");
            }
            queue.push_back(Submission {
                pts: pts_ns,
                pushed: Instant::now(),
                received,
            });
        }

        self.appsrc
            .push_buffer(buf)
            .map_err(|e| anyhow!("decoder appsrc push_buffer: {e:?}"))?;
        Ok(())
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}
