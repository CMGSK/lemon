use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gstreamer as gst;

use super::frame::Frame;
use super::machine::Player;
use super::pipeline::{AudioOut, Options, Signal};
use super::sound::Sound;
use super::state::{Event, Playback, PlayerState};

const SIZE: (u32, u32) = (160, 90);

#[gpui_kit::test]
fn clips_share_one_background_plugin_scan(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        assert_eq!(super::video_support(cx), None);
        assert_eq!(super::video_support(cx), None);
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(super::video_support(cx), Some(super::available()));
    });
}

/// A one second 320x180 mp4 with a sine tone.
fn clip(dir: &Path) -> String {
    let path = dir.join("clip.mp4");
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=320x180:rate=30",
        ])
        .args(["-f", "lavfi", "-i", "sine=duration=1"])
        .args(["-c:v", "mpeg4", "-c:a", "aac", "-shortest"])
        .arg(&path)
        .status()
        .expect("run ffmpeg from the dev shell");
    assert!(status.success(), "ffmpeg failed");
    gst::glib::filename_to_uri(&path, None)
        .expect("file uri")
        .into()
}

/// A one second 320x180 VP9 WebM with an alpha channel, like animated
/// stickers: decodes to a format the VA-API scaler refuses.
fn transparent_clip(dir: &Path) -> String {
    let path = dir.join("clip.webm");
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=320x180:rate=30",
        ])
        .args(["-c:v", "libvpx-vp9", "-pix_fmt", "yuva420p"])
        .arg(&path)
        .status()
        .expect("run ffmpeg from the dev shell");
    assert!(status.success(), "ffmpeg failed");
    gst::glib::filename_to_uri(&path, None)
        .expect("file uri")
        .into()
}

struct Run {
    states: Vec<PlayerState>,
    frames: Vec<(u32, u32, usize)>,
}

/// Plays until `done` holds for the run so far, or `limit` passes.
async fn play(
    mut player: Player,
    mut signals: UnboundedReceiver<Signal>,
    limit: Duration,
    done: impl Fn(&Run) -> bool,
) -> Run {
    let mut run = Run {
        states: Vec::new(),
        frames: Vec::new(),
    };
    player.handle(Event::Play);
    let deadline = Instant::now() + limit;
    while !done(&run) {
        let left = deadline.saturating_duration_since(Instant::now());
        let Ok(Some(signal)) = tokio::time::timeout(left, signals.next()).await else {
            break;
        };
        let frame = deliver(&mut player, signal);
        run.frames.extend(frame.map(|frame| {
            let pixels = frame.packed().map_or(0, |pixels| pixels.len());
            (frame.width(), frame.height(), pixels)
        }));
        if run.states.last() != Some(player.state()) {
            run.states.push(player.state().clone());
        }
    }
    run
}

/// Hands `signal` to `player`, and returns the frame it announced.
fn deliver(player: &mut Player, signal: Signal) -> Option<Frame> {
    match signal {
        Signal::Opened { result, size } => player.finish_open(result, size),
        Signal::Frame => return player.take_frame(),
        Signal::Settled => player.settled(),
        Signal::NeedsCpu => player.fall_back_to_cpu(),
        Signal::Event(event) => player.handle(event),
    }
    None
}

fn open(uri: String, playback: Playback) -> (Player, UnboundedReceiver<Signal>) {
    assert!(super::available(), "GStreamer elements missing");
    let options = Options {
        playback,
        size: SIZE,
        audio: AudioOut::Discard,
    };
    Player::new(uri, options, Sound::default())
}

#[tokio::test]
async fn a_watched_clip_plays_to_its_end_in_bgra_frames() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (player, signals) = open(clip(dir.path()), Playback::Watch);

    let run = play(player, signals, Duration::from_secs(10), |run| {
        run.states.last() == Some(&PlayerState::Ended)
    })
    .await;

    let playing = run
        .states
        .iter()
        .position(|state| matches!(state, PlayerState::Playing(_)));
    let ended = run
        .states
        .iter()
        .position(|state| *state == PlayerState::Ended);
    assert!(
        matches!((playing, ended), (Some(playing), Some(ended)) if playing < ended),
        "states: {:?}",
        run.states
    );
    let pixels = (SIZE.0 * SIZE.1 * 4) as usize;
    assert!(!run.frames.is_empty());
    assert!(
        run.frames
            .iter()
            .all(|&frame| frame == (SIZE.0, SIZE.1, pixels))
    );
}

#[tokio::test]
async fn a_looping_clip_keeps_playing_past_its_end() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (player, signals) = open(clip(dir.path()), Playback::Loop);

    let run = play(player, signals, Duration::from_secs(10), |run| {
        run.frames.len() > 40
    })
    .await;

    assert!(
        matches!(run.states.last(), Some(PlayerState::Playing(_))),
        "states: {:?}",
        run.states
    );
    // Thirty frames a second, for more than one pass.
    assert!(run.frames.len() > 40, "{} frames", run.frames.len());
}

#[tokio::test]
async fn an_ended_clip_plays_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut player, mut signals) = open(clip(dir.path()), Playback::Watch);
    player.handle(Event::Play);
    let mut replayed = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut states = Vec::new();
    while !(replayed && matches!(player.state(), PlayerState::Playing(_))) {
        let left = deadline.saturating_duration_since(Instant::now());
        let Ok(Some(signal)) = tokio::time::timeout(left, signals.next()).await else {
            break;
        };
        deliver(&mut player, signal);
        if !replayed && *player.state() == PlayerState::Ended {
            replayed = true;
            player.handle(Event::Play);
        }
        if states.last() != Some(player.state()) {
            states.push(player.state().clone());
        }
    }

    assert!(
        replayed && matches!(player.state(), PlayerState::Playing(_)),
        "states: {states:?}"
    );
}

#[tokio::test]
async fn a_drag_of_seeks_lands_on_the_last_and_shows_it_while_paused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut player, mut signals) = open(clip(dir.path()), Playback::Watch);
    let mut next = async |player: &mut Player, limit: Duration| {
        let Ok(Some(signal)) = tokio::time::timeout(limit, signals.next()).await else {
            return None;
        };
        let framed = matches!(signal, Signal::Frame);
        deliver(player, signal);
        Some(framed)
    };
    player.handle(Event::Play);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !matches!(player.state(), PlayerState::Playing(_)) && Instant::now() < deadline {
        next(&mut player, Duration::from_secs(1)).await;
    }
    player.handle(Event::Pause);
    while next(&mut player, Duration::from_millis(300))
        .await
        .is_some()
    {}
    player.poll();
    assert!(
        player
            .state()
            .progress()
            .and_then(|progress| progress.duration)
            .is_some()
    );

    for fraction in [0.2, 0.5, 0.8] {
        player.seek(fraction);
    }
    let mut shown = false;
    while (player.seeking() || !shown) && Instant::now() < deadline {
        shown |= next(&mut player, Duration::from_secs(1)).await == Some(true);
    }
    player.poll();

    let position = player.state().progress().expect("progress").position;
    assert!(!player.seeking());
    assert!(shown, "no frame after seeking while paused");
    assert!(
        position.abs_diff(Duration::from_millis(800)) < Duration::from_millis(50),
        "landed at {position:?}"
    );
}

#[tokio::test]
async fn a_resize_reaches_the_frames_playing_and_paused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut player, mut signals) = open(clip(dir.path()), Playback::Watch);
    // Whether a frame of `size` came within `limit`.
    let mut frame_of = async |player: &mut Player, size: (u32, u32), limit: Duration| {
        let deadline = Instant::now() + limit;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(Some(signal)) = tokio::time::timeout(left, signals.next()).await else {
                return false;
            };
            let frame = deliver(player, signal);
            if frame.is_some_and(|frame| (frame.width(), frame.height()) == size) {
                return true;
            }
        }
    };
    let wait = Duration::from_secs(3);

    player.handle(Event::Play);
    assert!(frame_of(&mut player, SIZE, wait).await, "no first frame");
    player.resize((240, 136));
    assert!(
        frame_of(&mut player, (240, 136), wait).await,
        "no resized frame while playing"
    );

    player.handle(Event::Pause);
    // Lets the pause settle; no frame is this small.
    frame_of(&mut player, (0, 0), Duration::from_millis(300)).await;
    player.resize((320, 180));
    assert!(
        frame_of(&mut player, (320, 180), wait).await,
        "no resized frame while paused"
    );
}

#[tokio::test]
async fn odd_dimensions_scale_and_convert_cleanly() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert!(super::available(), "GStreamer elements missing");
    let odd = (201, 113);
    let options = Options {
        playback: Playback::Watch,
        size: odd,
        audio: AudioOut::Discard,
    };
    let (player, signals) = Player::new(clip(dir.path()), options, Sound::default());
    let run = play(player, signals, Duration::from_secs(10), |run| {
        run.states.last() == Some(&PlayerState::Ended)
    })
    .await;
    let pixels = (odd.0 * odd.1 * 4) as usize;
    assert!(!run.frames.is_empty());
    assert!(
        run.frames
            .iter()
            .all(|&frame| frame == (odd.0, odd.1, pixels))
    );
}

#[tokio::test]
async fn pausing_while_opening_holds_the_pipeline_once_ready() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut player, mut signals) = open(clip(dir.path()), Playback::Watch);
    player.handle(Event::Play);
    // Pause immediately before the background `Pipeline::open` finishes.
    player.handle(Event::Pause);
    assert!(matches!(player.state(), PlayerState::Paused(_)));

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut opened = false;
    while !opened && Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        let Ok(Some(signal)) = tokio::time::timeout(left, signals.next()).await else {
            break;
        };
        opened |= matches!(signal, Signal::Opened { .. });
        deliver(&mut player, signal);
    }
    assert!(opened, "pipeline did not finish opening");
    assert!(matches!(player.state(), PlayerState::Paused(_)));
}

#[tokio::test]
async fn a_transparent_webm_plays_instead_of_failing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (player, signals) = open(transparent_clip(dir.path()), Playback::Watch);

    let run = play(player, signals, Duration::from_secs(10), |run| {
        matches!(
            run.states.last(),
            Some(PlayerState::Ended | PlayerState::Failed(_))
        )
    })
    .await;

    assert_eq!(
        run.states.last(),
        Some(&PlayerState::Ended),
        "states: {:?}",
        run.states
    );
    let pixels = (SIZE.0 * SIZE.1 * 4) as usize;
    assert!(!run.frames.is_empty());
    assert!(
        run.frames
            .iter()
            .all(|&frame| frame == (SIZE.0, SIZE.1, pixels))
    );
}
