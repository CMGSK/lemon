//! Measures what an animated attachment costs in the real chat view: the app
//! signs in to a local server, opens a channel of 40 text messages and one
//! animated image, and points at the image so it plays, or at a text message
//! for the idle control. Prints one `BENCH {json}` line, and fails instead
//! when the image did not play, or played when it should not have. An image
//! the chat gives no player, which GPUI plays by itself, is left to the
//! script to judge by the window's redraws.
//!
//! - `LEMON_BENCH_FILE`: the GIF or WebP to attach.
//! - `LEMON_BENCH_POINTER`: `image` (default) or `text`.
//! - `LEMON_BENCH_SECONDS`: how long to measure, 10 by default.
//!
//! It draws in a real window, so run it in a compositor of its own, as
//! bench/chat_animation.sh does.

// Its `usage_since` serves the window bench, where GPUI owns the first thread.
#[allow(dead_code)]
#[path = "../../../../examples/window_bench/threads.rs"]
mod threads;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail, ensure};
use futures::FutureExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Entity, ImageId, InputEvent as _,
    Modifiers, MouseMoveEvent, Pixels, Point, WindowBounds, WindowOptions, application, assets,
    init, open_window, point, px, size,
};
use image::AnimationDecoder as _;
use crate::voice::live_tests::metrics::Sample;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::fake_server::{self, Files, History};
use super::{active_chat, select_channel};
use crate::animation::{Animation, Shown};
use crate::components::main_view::MainView;
use crate::components::sign_out_button::SignOutButton;
use crate::{emoji, fonts, runtime, settings};

const CHANNEL: &str = "10";
const TEXT_MESSAGES: usize = 40;
/// The row of the message with the image, the newest.
const IMAGE_ROW: usize = TEXT_MESSAGES;
const WARM_UP: Duration = Duration::from_secs(3);
/// A playing image must show at least this share of its frames.
const PLAYED: f64 = 0.8;

#[test]
#[ignore = "benchmark: draws in a real window, run through bench/chat_animation.sh"]
fn chat_animation() {
    let path = std::env::var("LEMON_BENCH_FILE").expect("LEMON_BENCH_FILE");
    let pointer = match std::env::var("LEMON_BENCH_POINTER").as_deref() {
        Ok("text") => Pointer::Text,
        _ => Pointer::Image,
    };
    let seconds = std::env::var("LEMON_BENCH_SECONDS")
        .ok()
        .and_then(|seconds| seconds.parse().ok())
        .unwrap_or(10);
    let fixture = Fixture::read(Path::new(&path)).unwrap();
    let history = History::default();
    let files = Files::from([(fixture.name.clone(), (fixture.kind, fixture.bytes.clone()))]);
    let (origin, auth, server) =
        fake_server::start(history.clone(), files, mpsc::unbounded_channel().0);
    history
        .lock()
        .unwrap()
        .insert(CHANNEL.into(), messages(&origin, &fixture));

    let (done, result) = std::sync::mpsc::channel();
    application()
        .with_assets(assets::AllAssets)
        .with_http_client(runtime::ImageClient::new())
        .run(move |cx| {
            init(cx);
            emoji::init(cx);
            settings::AppSettings::init(cx);
            fonts::init(cx);
            let tally = Tally::observe(cx);
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..WindowOptions::default()
            };
            let (window, main) = open_window(options, cx, |window, cx| {
                let sign_out = cx.new(|cx| SignOutButton::new(cx));
                cx.new(|cx| MainView::new(&auth, sign_out, window, cx))
            })
            .unwrap();
            cx.spawn(async move |cx| {
                let run = Run {
                    window,
                    main,
                    tally,
                    pointer,
                    seconds,
                    fixture,
                };
                let outcome = std::panic::AssertUnwindSafe(run.measure(cx))
                    .catch_unwind()
                    .await;
                done.send(outcome).unwrap();
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    server.abort();
    match result.recv().unwrap() {
        Ok(outcome) => println!("BENCH {}", outcome.unwrap()),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pointer {
    Image,
    Text,
}

struct Fixture {
    name: String,
    kind: &'static str,
    bytes: Vec<u8>,
    width: u32,
    height: u32,
    /// Frames per second it plays at, from its frame delays.
    fps: f64,
}

impl Fixture {
    fn read(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
        let name = path.file_name().context("no file name")?.to_string_lossy();
        let cursor = std::io::Cursor::new(&bytes);
        let (kind, frames) = match path.extension().and_then(|e| e.to_str()) {
            Some("gif") => (
                "image/gif",
                image::codecs::gif::GifDecoder::new(cursor)?.into_frames(),
            ),
            Some("webp") => (
                "image/webp",
                image::codecs::webp::WebPDecoder::new(cursor)?.into_frames(),
            ),
            _ => bail!("{} is neither a GIF nor a WebP", path.display()),
        };
        // One frame at a time: holding them all would add hundreds of MiB to
        // the peak memory this measures.
        let (mut count, mut total, mut size) = (0, 0.0, (0, 0));
        for frame in frames {
            let frame = frame?;
            if count == 0 {
                size = frame.buffer().dimensions();
            }
            count += 1;
            // As the decoder does, which plays 10 ms or less as 100 ms.
            let delay = Duration::from(frame.delay());
            total += if delay <= Duration::from_millis(10) { 0.1 } else { delay.as_secs_f64() };
        }
        ensure!(count > 1, "{} is not animated", path.display());
        let (width, height) = size;
        Ok(Self {
            name: name.into_owned(),
            kind,
            width,
            height,
            fps: count as f64 / total,
            bytes,
        })
    }
}

/// A day of chat by a few people, then the image, newest last.
fn messages(origin: &str, fixture: &Fixture) -> Vec<Value> {
    const AUTHORS: [&str; 4] = ["mira", "theo", "jun", "sasha"];
    const LINES: [&str; 10] = [
        "morning! anyone up for reviewing the gateway reconnect patch?",
        "sure, give me ten minutes to finish this coffee",
        "the backoff looks right but I think we drop the resume token when the socket closes with 4009",
        "good catch, that path never had a test",
        "lol",
        "I can pair on it after lunch if that helps. I also want to look at why the member list flickers when someone joins a voice channel while you're scrolled up",
        "https://example.com/issues/412 has the repro steps",
        "pushed a fix, CI is running",
        "nice 🎉",
        "also the release notes need a line about the new emoji picker, I'll write it tonight unless someone beats me to it",
    ];
    let start = jiff::Timestamp::from_second(1_780_000_000).unwrap();
    let message = |index: usize, author: usize, content: &str| {
        let at = start + jiff::SignedDuration::from_secs(index as i64 * 97);
        json!({
            "id": (1000 + index).to_string(), "channel_id": CHANNEL, "type": 0,
            "timestamp": at.to_string(), "content": content,
            "author": {"id": (100 + author).to_string(), "username": AUTHORS[author]},
        })
    };
    let mut messages: Vec<Value> = (0..TEXT_MESSAGES)
        .map(|index| {
            message(
                index,
                (index / 3 + index % 2) % 4,
                LINES[index % LINES.len()],
            )
        })
        .collect();
    let mut image = message(TEXT_MESSAGES, 0, "this is how it looks now");
    image["attachments"] = json!([{
        "id": "9", "filename": fixture.name, "size": fixture.bytes.len(),
        "content_type": fixture.kind, "width": fixture.width, "height": fixture.height,
        "url": format!("{origin}/files/{}", fixture.name),
    }]);
    messages.push(image);
    messages
}

/// What every animation in the window showed, counted on each notify: the
/// player notifies itself once per frame it asks for while it plays.
#[derive(Default)]
struct Tally {
    /// Notifies from players stepping through frames.
    playing_notifies: u64,
    /// Times a streamed player showed a frame other than the last one.
    stream_frames: u64,
    /// What the latest player to notify showed.
    shown: Option<Shown>,
    last_stream_frame: Option<ImageId>,
}

impl Tally {
    fn observe(cx: &mut App) -> Rc<RefCell<Self>> {
        let tally = Rc::new(RefCell::new(Self::default()));
        let observer = tally.clone();
        cx.observe_new(move |_: &mut Animation, _, cx| {
            let tally = observer.clone();
            cx.observe_self(move |animation, _| {
                tally.borrow_mut().note(animation.shown_for_test())
            })
            .detach();
        })
        .detach();
        tally
    }

    fn note(&mut self, shown: Shown) {
        self.shown = Some(shown);
        match shown {
            Shown::Cached => self.playing_notifies += 1,
            Shown::Stream(frame) => {
                self.playing_notifies += 1;
                if self.last_stream_frame.replace(frame) != Some(frame) {
                    self.stream_frames += 1;
                }
            }
            _ => (),
        }
    }
}

struct Run {
    window: AnyWindowHandle,
    main: Entity<MainView>,
    tally: Rc<RefCell<Tally>>,
    pointer: Pointer,
    seconds: u64,
    fixture: Fixture,
}

impl Run {
    async fn measure(self, cx: &mut AsyncApp) -> Result<Value> {
        let started = Instant::now();
        select_channel(CHANNEL, "general", &self.main, cx);
        self.wait_for("the history", Duration::from_secs(20), cx, |run, cx| {
            active_chat(&run.main, cx)
                .read(cx)
                .deliveries_for_test()
                .len()
                == TEXT_MESSAGES + 1
        })
        .await?;
        // The chat gives a GIF or WebP a player, which shows a poster and
        // plays on hover. Anything else is a plain image GPUI plays by itself,
        // which the script tells by the window's redraws instead.
        let player = self
            .wait_for("the poster", Duration::from_secs(5), cx, |run, _| {
                run.tally.borrow().shown == Some(Shown::Still)
            })
            .await
            .is_ok();
        let hover = self.pointer == Pointer::Image && player;
        if hover {
            let image_at = self.find_image_row(cx).await?;
            self.move_pointer(image_at, cx)?;
            self.wait_for("playback", Duration::from_secs(20), cx, |run, _| {
                matches!(
                    run.tally.borrow().shown,
                    Some(Shown::Cached | Shown::Stream(_))
                )
            })
            .await?;
        } else {
            // Near the top of the chat, over text: the image is the newest
            // message, at the bottom.
            self.move_pointer(point(px(1100.), px(300.)), cx)?;
        }
        let hovered = cx.update(|cx| active_chat(&self.main, cx).read(cx).hovered_for_test());
        let expected = hover.then_some(IMAGE_ROW);
        ensure!(
            hovered == expected,
            "hovered row {hovered:?}, expected {expected:?}"
        );
        let ready = started.elapsed();
        self.sleep(WARM_UP, cx).await;

        // Lines the script counts Wayland commits between, when it runs this
        // with WAYLAND_DEBUG: on stderr, where libwayland logs them.
        eprintln!("BENCH_WINDOW start");
        let (before, thread_before) = (Sample::now(), threads::sample());
        let (notifies_before, frames_before) = {
            let tally = self.tally.borrow();
            (tally.playing_notifies, tally.stream_frames)
        };
        self.sleep(Duration::from_secs(self.seconds), cx).await;
        eprintln!("BENCH_WINDOW end");
        let usage = Sample::now().usage_since(&before);
        // GPUI runs on the test's thread, which this runs on, not the first.
        let gpui_thread = unsafe { libc::gettid() } as u32;
        let thread_usage = threads::sample().usage_on(&thread_before, gpui_thread);
        let tally = self.tally.borrow();
        let seconds = (Sample::now().at() - before.at()).as_secs_f64();
        let notifies = (tally.playing_notifies - notifies_before) as f64 / seconds;
        let frames = (tally.stream_frames - frames_before) as f64 / seconds;
        let shown = tally.shown;
        drop(tally);
        // GPUI's `img` steps a cached animation's frames inside the element,
        // so its notifies are the evidence it ran: one per frame it asks for,
        // at least as many as the animation has frames.
        let played = match shown {
            Some(Shown::Stream(_)) => frames,
            Some(Shown::Cached) => notifies,
            _ => 0.0,
        };
        match (self.pointer, player) {
            (Pointer::Image, true) => ensure!(
                played >= self.fixture.fps * PLAYED,
                "showed {played:.1} frames/s of {:.1}: did not play ({shown:?})",
                self.fixture.fps
            ),
            (Pointer::Image, false) => (),
            (Pointer::Text, _) => ensure!(
                notifies == 0.0 && frames == 0.0,
                "played while not hovered: {notifies:.1} notifies/s, {frames:.1} frames/s"
            ),
        }
        Ok(json!({
            "file": self.fixture.name,
            "pointer": format!("{:?}", self.pointer).to_lowercase(),
            "seconds": seconds,
            "ready_seconds": ready.as_secs_f64(),
            "player": player,
            "animation": {
                "shown": shown.map(|shown| format!("{shown:?}").split('(').next().unwrap().to_owned()),
                "fps": self.fixture.fps,
                "stream_frames_per_second": frames,
                "notifies_per_second": notifies,
            },
            "process": {
                "cpu_percent": usage.cpu_percent,
                "gpu_engine_percent": usage.engines,
                "rss_mib": usage.rss_mib,
                "peak_rss_mib": usage.peak_rss_mib,
                "vram_mib": usage.vram_mib,
                "gtt_mib": usage.gtt_mib,
            },
            "main_thread_cpu_percent": thread_usage.main,
            "threads": thread_usage.busiest(8),
        }))
    }

    /// Moves the pointer up the chat from the bottom until the image's row
    /// is hovered, and returns a point in the middle of that row.
    async fn find_image_row(&self, cx: &mut AsyncApp) -> Result<Point<Pixels>> {
        let x = px(1100.);
        let mut hits = Vec::new();
        for y in (100..1060).rev().step_by(10) {
            let at = point(x, px(y as f32));
            self.move_pointer(at, cx)?;
            self.sleep(Duration::from_millis(16), cx).await;
            let hovered = cx.update(|cx| active_chat(&self.main, cx).read(cx).hovered_for_test());
            match (hovered == Some(IMAGE_ROW), hits.is_empty()) {
                (true, _) => hits.push(at),
                (false, false) => break,
                (false, true) => (),
            }
        }
        ensure!(hits.len() > 2, "found no row for the image");
        Ok(hits[hits.len() / 2])
    }

    fn move_pointer(&self, position: Point<Pixels>, cx: &mut AsyncApp) -> Result<()> {
        self.window.update(cx, |_, window, cx| {
            let event = MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers: Modifiers::default(),
            };
            window.dispatch_event(event.to_platform_input(), cx);
        })
    }

    async fn wait_for(
        &self,
        what: &str,
        limit: Duration,
        cx: &mut AsyncApp,
        done: impl Fn(&Self, &App) -> bool,
    ) -> Result<()> {
        let started = Instant::now();
        while !cx.update(|cx| done(self, cx)) {
            ensure!(started.elapsed() < limit, "timed out waiting for {what}");
            self.sleep(Duration::from_millis(20), cx).await;
        }
        Ok(())
    }

    async fn sleep(&self, duration: Duration, cx: &mut AsyncApp) {
        cx.background_executor().timer(duration).await;
    }
}
