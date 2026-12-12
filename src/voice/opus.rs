//! GStreamer Opus encoder & decoder operating on 48 kHz S16LE PCM.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, anyhow};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

pub const SAMPLE_RATE: u32 = 48_000;
/// 20 ms Opus frame = 960 samples per channel at 48 kHz.
pub const FRAME_SAMPLES: usize = 960;

pub struct OpusEncoder {
    pipeline: gst::Pipeline,
    appsrc: gst_app::AppSrc,
    appsink: gst_app::AppSink,
    encoder: gst::Element,
    channels: u32,
    sample_cursor: AtomicU64,
}

impl OpusEncoder {
    pub fn new(channels: u32, bitrate_bps: u64, voice: bool) -> Result<Self> {
        gst::init()?;
        let pipeline = gst::Pipeline::new();
        let appsrc = gst_app::AppSrc::builder()
            .name("aud_src")
            .format(gst::Format::Time)
            .is_live(true)
            .do_timestamp(false)
            .build();
        let caps = gst::Caps::builder("audio/x-raw")
            .field("format", "S16LE")
            .field("layout", "interleaved")
            .field("rate", SAMPLE_RATE as i32)
            .field("channels", channels as i32)
            .build();
        appsrc.set_caps(Some(&caps));

        let bitrate = bitrate_bps.clamp(6_000, 510_000) as i32;
        let audio_type = if voice { "voice" } else { "generic" };

        let encoder = gst::ElementFactory::make("opusenc")
            .name("aud_enc")
            .property("bitrate", bitrate)
            .property("inband-fec", true)
            .property_from_str("frame-size", "20")
            .property_from_str("audio-type", audio_type)
            .build()
            .context("create opusenc")?;

        let appsink = gst_app::AppSink::builder()
            .name("aud_sink")
            .sync(false)
            .build();

        pipeline.add_many([appsrc.upcast_ref(), &encoder, appsink.upcast_ref()])?;
        gst::Element::link_many([appsrc.upcast_ref(), &encoder, appsink.upcast_ref()])?;
        pipeline.set_state(gst::State::Playing)?;

        Ok(Self {
            pipeline,
            appsrc,
            appsink,
            encoder,
            channels,
            sample_cursor: AtomicU64::new(0),
        })
    }

    pub fn set_bitrate(&self, bitrate_bps: u64) {
        let bitrate = bitrate_bps.clamp(6_000, 510_000) as i32;
        self.encoder.set_property("bitrate", bitrate);
    }

    /// Encodes one 20 ms frame (`FRAME_SAMPLES * channels` i16 samples) into an Opus packet.
    /// Returns `(opus_packet, rtp_timestamp_samples)`.
    pub fn encode_20ms(&self, pcm: &[i16]) -> Result<(Arc<[u8]>, u64)> {
        let samples_per_ch = pcm.len() / self.channels as usize;
        let ts_samples = self
            .sample_cursor
            .fetch_add(samples_per_ch as u64, Ordering::Relaxed);
        let pts_ns = ts_samples * 1_000_000_000 / u64::from(SAMPLE_RATE);
        let dur_ns = samples_per_ch as u64 * 1_000_000_000 / u64::from(SAMPLE_RATE);

        let mut buf = gst::Buffer::with_size(std::mem::size_of_val(pcm))?;
        {
            let buf_mut = buf.get_mut().unwrap();
            buf_mut.set_pts(gst::ClockTime::from_nseconds(pts_ns));
            buf_mut.set_duration(gst::ClockTime::from_nseconds(dur_ns));
            let mut map = buf_mut.map_writable()?;
            let (dst_chunks, _) = map.as_mut_slice().as_chunks_mut::<2>();
            for (chunk, &s) in dst_chunks.iter_mut().zip(pcm.iter()) {
                *chunk = s.to_le_bytes();
            }
        }
        self.appsrc
            .push_buffer(buf)
            .map_err(|e| anyhow!("opus appsrc push: {e:?}"))?;

        let sample = self
            .appsink
            .try_pull_sample(gst::ClockTime::from_mseconds(500))
            .ok_or_else(|| anyhow!("opusenc timed out"))?;
        let out_buf = sample
            .buffer()
            .ok_or_else(|| anyhow!("empty opus sample"))?;
        let map = out_buf.map_readable()?;
        Ok((Arc::from(map.as_slice()), ts_samples))
    }
}

impl Drop for OpusEncoder {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// Decodes arbitrary Opus packets (mono or stereo) into 48 kHz interleaved stereo S16LE PCM.
pub struct OpusDecoder {
    pipeline: gst::Pipeline,
    appsrc: gst_app::AppSrc,
}

impl OpusDecoder {
    pub fn new(mut output: impl FnMut(&[i16]) + Send + 'static) -> Result<Self> {
        gst::init()?;
        let pipeline = gst::Pipeline::new();
        let appsrc = gst_app::AppSrc::builder()
            .name("aud_dec_src")
            .max_buffers(5)
            .leaky_type(gst_app::AppLeakyType::Downstream)
            .format(gst::Format::Time)
            .is_live(true)
            .do_timestamp(false)
            .build();
        let src_caps = gst::Caps::builder("audio/x-opus")
            .field("channel-mapping-family", 0i32)
            .field("rate", SAMPLE_RATE as i32)
            .field("channels", 2i32)
            .build();
        appsrc.set_caps(Some(&src_caps));

        let decoder = gst::ElementFactory::make("opusdec")
            .name("aud_dec")
            .property("use-inband-fec", true)
            .build()
            .context("create opusdec")?;

        let sink_caps = gst::Caps::builder("audio/x-raw")
            .field("format", "S16LE")
            .field("layout", "interleaved")
            .field("rate", SAMPLE_RATE as i32)
            .field("channels", 2i32)
            .build();
        let appsink = gst_app::AppSink::builder()
            .name("aud_dec_sink")
            .caps(&sink_caps)
            .sync(false)
            .build();

        // GStreamer already schedules each pipeline. Drain on its streaming
        // thread instead of blocking another OS thread per participant.
        let mut pcm = Vec::with_capacity(FRAME_SAMPLES * 2);
        appsink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let buf = sample.buffer().ok_or(gst::FlowError::Error)?;
                    let map = buf.map_readable().map_err(|_| gst::FlowError::Error)?;
                    pcm.clear();
                    pcm.extend(
                        map.as_slice()
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|&pair| i16::from_le_bytes(pair)),
                    );
                    output(&pcm);
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        pipeline.add_many([appsrc.upcast_ref(), &decoder, appsink.upcast_ref()])?;
        gst::Element::link_many([appsrc.upcast_ref(), &decoder, appsink.upcast_ref()])?;
        pipeline.set_state(gst::State::Playing)?;

        Ok(Self { pipeline, appsrc })
    }

    pub fn failed(&self) -> bool {
        self.pipeline
            .bus()
            .and_then(|bus| bus.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos]))
            .is_some()
    }

    pub fn push(&self, packet: Arc<[u8]>, pts_ns: u64) -> Result<()> {
        let mut buffer = gst::Buffer::from_slice(packet);
        buffer
            .get_mut()
            .unwrap()
            .set_pts(gst::ClockTime::from_nseconds(pts_ns));
        self.appsrc
            .push_buffer(buffer)
            .map_err(|e| anyhow!("opusdec appsrc push: {e:?}"))?;
        Ok(())
    }
}

impl Drop for OpusDecoder {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callback_decodes_twenty_ms_of_stereo_audio() {
        let (tx, rx) = std::sync::mpsc::channel();
        let decoder = OpusDecoder::new(move |pcm| {
            let _ = tx.send(pcm.len());
        })
        .unwrap();
        for i in 0..4 {
            decoder
                .push(Arc::from([0xf8, 0xff, 0xfe]), i * 20_000_000)
                .unwrap();
        }
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap(),
            FRAME_SAMPLES * 2
        );
    }
}
