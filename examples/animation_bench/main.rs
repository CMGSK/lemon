//! Compares animation playback through GPUI's image atlas and a bounded
//! decoder feeding a reusable texture. Run with bench/animations.sh. The
//! `decode` mode times decoding alone, old `image` path against the direct one.
mod decode;
#[allow(dead_code)]
#[path = "../../src/voice/live_tests/metrics.rs"]
mod metrics;

use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::time::Instant;

use decode::Pixels as Frame;
use gpui_kit::*;
use metrics::Sample;
use serde_json::json;

struct Playback {
    frames: Receiver<Frame>,
    expected: usize,
    current: Option<Frame>,
    texture: Option<DynamicTexture>,
    start: Sample,
    replay: Option<Sample>,
    first: Option<Instant>,
    next: Instant,
    painted: usize,
    late: usize,
    frames_per_loop: usize,
}

impl Playback {
    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let now = Instant::now();
        if now >= self.next {
            if self.painted == self.expected {
                let end = Sample::now();
                let usage = end.usage_since(&self.start);
                let replay = end.usage_since(self.replay.as_ref().unwrap());
                println!(
                    "BENCH {}",
                    json!({
                        "painted": self.painted, "late": self.late,
                        "first_ms": (self.first.unwrap()-self.start.at()).as_secs_f64()*1000.,
                        "peak_rss_mib": usage.peak_rss_mib, "vram_mib": usage.vram_mib,
                        "replay_cpu_percent": replay.cpu_percent, "total_cpu_percent": usage.cpu_percent,
                        "replay_seconds": (end.at()-self.replay.as_ref().unwrap().at()).as_secs_f64()
                    })
                );
                cx.quit();
                return;
            }
            match self.frames.try_recv() {
                Ok(frame) => {
                    let delay = frame.delay();
                    assert!(!delay.is_zero());
                    if self.painted == self.frames_per_loop {
                        self.replay = Some(Sample::now());
                    }
                    if self.painted == 0 {
                        self.first = Some(now);
                        self.next = now;
                    } else if now - self.next >= delay {
                        self.late += 1;
                    }
                    self.next += delay;
                    if let Frame::Streamed(frame) = &frame {
                        let buf = frame.buffer();
                        let region = Bounds::new(
                            point(DevicePixels(0), DevicePixels(0)),
                            size(
                                DevicePixels(buf.width() as i32),
                                DevicePixels(buf.height() as i32),
                            ),
                        );
                        let stride = buf.width() * 4;
                        if let Some(texture) = self.texture {
                            window
                                .update_dynamic_texture(texture, region, buf, stride)
                                .unwrap();
                        } else {
                            self.texture = Some(
                                window
                                    .create_dynamic_texture(region.size, buf, stride)
                                    .unwrap(),
                            );
                        }
                    }
                    self.current = Some(frame);
                    self.painted += 1;
                }
                Err(TryRecvError::Empty) => (),
                Err(TryRecvError::Disconnected) => panic!("decoder ended early"),
            }
        }
        match &self.current {
            Some(Frame::Cached(image, index)) => window
                .paint_image(
                    bounds,
                    bounds,
                    Corners::default(),
                    image.clone(),
                    *index,
                    false,
                )
                .unwrap(),
            Some(Frame::Streamed(_)) => window
                .paint_dynamic_texture(bounds, self.texture.unwrap())
                .unwrap(),
            None => (),
        }
        window.request_animation_frame();
    }
}

struct View {
    playback: Option<Playback>,
    bytes: Option<Vec<u8>>,
    streaming: bool,
    frames: usize,
    loops: usize,
}

impl Render for View {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                this.update(cx, |this, cx| {
                    let playback = this.playback.get_or_insert_with(|| {
                        let start = Sample::now();
                        let bytes = this.bytes.take().unwrap();
                        let (sender, frames) = sync_channel(1);
                        let (streaming, loops) = (this.streaming, this.loops);
                        std::thread::spawn(move || {
                            decode::produce(bytes, streaming, loops, sender).unwrap()
                        });
                        Playback {
                            frames,
                            expected: this.frames * loops,
                            frames_per_loop: this.frames,
                            current: None,
                            texture: None,
                            next: start.at(),
                            start,
                            replay: None,
                            first: None,
                            painted: 0,
                            late: 0,
                        }
                    });
                    playback.paint(bounds, window, cx);
                });
            },
        )
        .w(px(400.))
        .h(px(300.))
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    anyhow::ensure!(
        matches!(args.as_slice(), [mode, _] if mode == "verify")
            || matches!(args.as_slice(), [mode, _, _] if mode == "decode")
            || matches!(args.as_slice(), [mode, _, _, _] if mode == "cached" || mode == "stream"),
        "usage: animation_bench verify FILE | decode FILE RUNS | {{cached|stream}} FILE FRAMES LOOPS"
    );
    let bytes = std::fs::read(&args[1])?;
    if args[0] == "verify" {
        println!("{}", decode::verify(bytes)?);
        return Ok(());
    }
    if args[0] == "decode" {
        println!("DECODE {}", decode::compare(bytes, args[2].parse()?)?);
        return Ok(());
    }
    let streaming = args[0] == "stream";
    let frames = args[2].parse::<usize>()?;
    let loops = args[3].parse::<usize>()?;
    anyhow::ensure!(frames > 0 && loops >= 2);
    application().run(move |cx| {
        init(cx);
        open_window(WindowOptions::default(), cx, move |_, cx| {
            cx.new(|_| View {
                playback: None,
                bytes: Some(bytes),
                streaming,
                frames,
                loops,
            })
        })
        .unwrap();
    });
    Ok(())
}
