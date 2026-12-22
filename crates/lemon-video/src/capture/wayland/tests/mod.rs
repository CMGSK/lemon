mod desktop;

use std::time::Duration;

use tokio::sync::{mpsc, watch};
use tokio::time::timeout;

use super::*;
use crate::capture::preview_frames;
use crate::capture::{CaptureEvent, CapturedFrame, FrameData};
use crate::settings::{Encoder, FrameRate, Resolution, ShareSettings};
use desktop::{Behaviour, Desktop};

const PATIENCE: Duration = Duration::from_secs(10);

struct Share {
    events: mpsc::UnboundedReceiver<CaptureEvent>,
    settings: watch::Sender<ShareSettings>,
    stop: watch::Sender<bool>,
}

fn share(desktop: &Desktop, target: CaptureTarget) -> Share {
    let (settings, settings_seen) = watch::channel(ShareSettings {
        resolution: Resolution::P720,
        frame_rate: FrameRate::Fps60,
        encoder: Encoder::Av1,
        limits: fluxer_model::ShareLimits {
            bitrate: 12_000_000,
            height: 2160,
            fps: 120,
        },
    });
    let (sent, events) = mpsc::unbounded_channel();
    let (stop, stopped) = watch::channel(false);
    let connection = desktop.connect();
    let mut publisher = Publisher::new(sent, settings_seen, preview_frames::channel().1);
    tokio::spawn(async move {
        recording::record(&connection, &target, stopped, &mut publisher)
            .await
            .ok();
        publisher.end();
    });
    Share {
        events,
        settings,
        stop,
    }
}

impl Share {
    async fn started(&mut self) -> std::sync::Arc<CapturedFrame> {
        let event = timeout(PATIENCE, self.events.recv()).await.unwrap();
        let Some(CaptureEvent::Started(_, video)) = event else {
            panic!("the share ended: {event:?}");
        };
        let mut frames = video.subscribe();
        let frame = timeout(PATIENCE, frames.wait_for(Option::is_some))
            .await
            .unwrap()
            .unwrap();
        frame.clone().unwrap()
    }

    async fn ended(&mut self) {
        let event = timeout(PATIENCE, self.events.recv()).await.unwrap();
        assert!(matches!(event, Some(CaptureEvent::Ended)), "{event:?}");
    }
}

fn window(id: &str) -> CaptureTarget {
    CaptureTarget::Window(id.into())
}

fn size(frame: &CapturedFrame) -> (u32, u32) {
    (frame.width, frame.height)
}

fn brightness(frame: &CapturedFrame) -> u8 {
    match &frame.data {
        FrameData::Cpu(nv12) => nv12[0],
        FrameData::Gpu { .. } => panic!("the fake desktop only offers shared memory"),
    }
}

#[test]
fn windows_and_screens_are_listed_without_our_own_window() {
    let desktop = Desktop::start(Behaviour::default());
    let owners = Owners::from([("ours".into(), std::process::id()), ("game".into(), 1)]);

    let found = list(&desktop.connect(), &owners).unwrap();

    let windows: Vec<_> = found
        .windows
        .iter()
        .map(|w| (&*w.name, &w.target))
        .collect();
    assert_eq!(
        windows,
        [
            ("Playing", &window("game")),
            ("org.example.Untitled", &window("untitled")),
        ]
    );
    let screens: Vec<_> = found
        .screens
        .iter()
        .map(|s| (&*s.name, &*s.detail))
        .collect();
    assert_eq!(screens, [("ACME Left", "DP-2"), ("DP-1", "DP-1")]);
}

#[tokio::test]
async fn a_still_window_is_sent_once_and_again_at_a_new_resolution() {
    let desktop = Desktop::start(Behaviour {
        size: (1600, 900),
        ..Behaviour::default()
    });
    let mut share = share(&desktop, window("game"));
    let first = share.started().await;
    assert_eq!(size(&first), (1280, 720));

    share
        .settings
        .send_modify(|settings| settings.resolution = Resolution::P1080);

    let second = share.started().await;
    assert_eq!(size(&second), (1600, 900));
    assert_eq!(brightness(&first), brightness(&second));
    assert_eq!(desktop.copies(), 1);
}

#[tokio::test]
async fn a_still_window_reaches_a_share_opened_while_a_preview_was_closing() {
    let desktop = Desktop::start(Behaviour::default());
    let mut preview = share(&desktop, window("game"));
    preview.started().await;
    let mut share = share(&desktop, window("game"));
    desktop.wait_for_sessions(2).await;

    preview.stop.send_replace(true);

    share.started().await;
}

#[tokio::test]
async fn a_resized_window_continues_at_its_new_size() {
    let desktop = Desktop::start(Behaviour::default());
    let mut share = share(&desktop, window("game"));
    assert_eq!(size(&*share.started().await), (640, 480));

    desktop.resize(320, 480);

    assert_eq!(size(&*share.started().await), (320, 480));
}

#[tokio::test]
async fn a_copy_that_fails_is_tried_again() {
    let desktop = Desktop::start(Behaviour {
        failures: 2,
        ..Behaviour::default()
    });
    let mut share = share(&desktop, window("game"));

    share.started().await;
}

#[tokio::test]
async fn a_share_ends_when_the_desktop_can_never_copy() {
    let desktop = Desktop::start(Behaviour {
        failures: u32::MAX,
        ..Behaviour::default()
    });

    share(&desktop, window("game")).ended().await;
}

#[tokio::test]
async fn a_share_ends_with_its_window() {
    let desktop = Desktop::start(Behaviour::default());
    let mut share = share(&desktop, window("game"));
    share.started().await;

    desktop.close();

    share.ended().await;
}

#[tokio::test]
async fn a_window_that_is_already_gone_ends_the_share() {
    let desktop = Desktop::start(Behaviour::default());

    share(&desktop, window("long gone")).ended().await;
}

#[tokio::test]
async fn stopping_ends_the_share_of_a_still_screen() {
    let desktop = Desktop::start(Behaviour::default());
    let mut share = share(&desktop, CaptureTarget::Screen("DP-1".into()));
    share.started().await;

    share.stop.send_replace(true);

    share.ended().await;
}
