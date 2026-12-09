//! Plays the benchmark fixtures in a real window. Serve the directory that
//! `bench/animations.sh` writes and point `ANIMATION_ORIGIN` at it:
//!
//! ```sh
//! ANIMATION_ORIGIN=http://127.0.0.1:8000 gamescope --backend headless --expose-wayland -- \
//!   env -u DISPLAY cargo test --bin lemon live_animation_smoke -- --ignored
//! ```

use std::collections::HashSet;
use std::time::Duration;

use super::{Animation, Playback, Surface};
use gpui_kit::{
    App, AppContext as _, AsyncApp, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, WeakEntity, Window, WindowOptions, application, div, init,
    open_window, px,
};

struct Host {
    url: SharedString,
    player: Option<WeakEntity<Animation>>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let player = Animation::for_url("fixture".into(), self.url.clone(), false, window, cx);
        self.player = Some(player.downgrade());
        div().w(px(400.)).h(px(300.)).child(player)
    }
}

fn player(host: &Entity<Host>, cx: &AsyncApp) -> Option<Entity<Animation>> {
    host.read_with(cx, |host, _| host.player.clone())
        .and_then(|player| player.upgrade())
}

#[test]
#[ignore]
fn live_animation_smoke() {
    let origin = std::env::var("ANIMATION_ORIGIN").expect("ANIMATION_ORIGIN");
    let (send, result) = std::sync::mpsc::channel();
    application()
        .with_http_client(crate::runtime::ImageClient::new())
        .run(move |cx: &mut App| {
            init(cx);
            let url = format!("{origin}/large.gif").into();
            let (_, host) = open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Host { url, player: None })
            })
            .unwrap();
            cx.spawn(async move |cx| {
                // A streamed clip shows distinct frames through one texture.
                let mut frames = HashSet::new();
                for _ in 0..60 {
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                    if let Some(player) = player(&host, cx) {
                        player.read_with(cx, |player, _| {
                            if let Playback::Stream(stream) = &player.playback
                                && matches!(stream.surface, Surface::Texture(_))
                            {
                                frames.insert(stream.current.id);
                            }
                        });
                    }
                    if frames.len() >= 4 {
                        break;
                    }
                }
                let large = host.read_with(cx, |host, _| host.player.clone()).unwrap();
                host.update(cx, |host, cx| {
                    host.url = format!("{origin}/small.gif").into();
                    cx.notify();
                });
                cx.background_executor()
                    .timer(Duration::from_millis(600))
                    .await;
                let cached = player(&host, cx).is_some_and(|player| {
                    player.read_with(cx, |player, _| {
                        matches!(&player.playback, Playback::Cached { image, .. } if image.frame_count() == 15)
                    })
                });
                send.send((frames.len(), cached, large.upgrade().is_none()))
                    .unwrap();
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    let (frames, cached, released) = result.recv().unwrap();
    assert!(
        frames >= 4 && cached && released,
        "frames {frames}, cached {cached}, released {released}"
    );
}
