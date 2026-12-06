//! A window laid out like the voice view while watching a share: members
//! down the side, the stream filling the rest, and controls with a stats line
//! that changes every second.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use tokio::sync::watch;

use crate::feed::{self, Fed};
use crate::pacing::Pacing;
use crate::runtime::RUNTIME;
use crate::{Options, Path, images};

enum Stream {
    /// Each frame is a new image GPUI uploads and draws.
    Images {
        frames: watch::Receiver<Option<Arc<RenderImage>>>,
        /// Kept in the window's sprite atlas until dropped.
        drawn: Option<Arc<RenderImage>>,
    },
    /// Frames are taken and dropped, as when something else draws them.
    Hidden,
}

pub struct BenchView {
    stream: Stream,
    pacing: Arc<Pacing>,
    fed: Fed,
    opened: Instant,
    _tasks: Vec<Task<()>>,
}

const MEMBERS: [&str; 12] = [
    "Ada", "Brook", "Cyrus", "Dana", "Ezra", "Fern", "Gus", "Hana", "Ivo", "June", "Kai", "Lena",
];

impl BenchView {
    pub fn new(
        options: &Options,
        pacing: Arc<Pacing>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (frames, fed) = feed::start(&options.size);
        let mut tasks = vec![cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })];
        let stream = match options.path {
            Path::Image => {
                let mut images = images::forward(frames);
                let receiver = images.clone();
                tasks.push(cx.spawn(async move |this, cx| {
                    while images.changed().await.is_ok() {
                        if this.update(cx, |_, cx| cx.notify()).is_err() {
                            return;
                        }
                    }
                }));
                Stream::Images {
                    frames: receiver,
                    drawn: None,
                }
            }
            Path::Hidden => {
                let mut frames = frames;
                RUNTIME.spawn(async move { while frames.recv().await.is_some() {} });
                Stream::Hidden
            }
        };
        cx.on_release(|this, cx| match &mut this.stream {
            Stream::Images { drawn, .. } => {
                if let Some(image) = drawn.take() {
                    cx.drop_image(image, None);
                }
            }
            Stream::Hidden => {}
        })
        .detach();
        Self {
            stream,
            pacing,
            fed,
            opened: Instant::now(),
            _tasks: tasks,
        }
    }

    pub fn fed(&self) -> Fed {
        self.fed.clone()
    }

    fn stream(&mut self, window: &mut Window, cx: &mut App) -> AnyElement {
        match &mut self.stream {
            Stream::Images { frames, drawn } => {
                let Some(frame) = frames.borrow().clone() else {
                    return div().into_any_element();
                };
                let new = !drawn.as_ref().is_some_and(|drawn| Arc::ptr_eq(drawn, &frame));
                if new {
                    self.pacing.record();
                    if let Some(previous) = drawn.replace(frame.clone()) {
                        cx.drop_image(previous, Some(window));
                    }
                }
                img(ImageSource::Render(frame))
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .into_any_element()
            }
            Stream::Hidden => div().into_any_element(),
        }
    }
}

impl Render for BenchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stream = self.stream(window, cx);
        let stats = format!(
            "{} s watching · {} frames shown",
            self.opened.elapsed().as_secs(),
            self.pacing.count()
        );
        div()
            .size_full()
            .flex()
            .flex_row()
            .bg(rgb(0x1e1f22))
            .text_color(rgb(0xdbdee1))
            .text_sm()
            .child(members())
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(48.))
                            .px_4()
                            .flex()
                            .items_center()
                            .child("Voice · general · Lena is sharing"),
                    )
                    .child(div().flex_1().min_h_0().bg(rgb(0x000000)).child(stream))
                    .child(controls(stats)),
            )
    }
}

fn members() -> impl IntoElement {
    div()
        .w(px(260.))
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .bg(rgb(0x2b2d31))
        .children(MEMBERS.iter().enumerate().map(|(index, name)| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .p_1()
                .rounded_md()
                .child(
                    div()
                        .size(px(32.))
                        .rounded_full()
                        .bg(rgb(0x5865f2 + index as u32 * 0x0a0a00)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(*name)
                        .child(div().text_xs().text_color(rgb(0x949ba4)).child(
                            if index % 3 == 0 { "muted" } else { "in voice" },
                        )),
                )
        }))
}

fn controls(stats: String) -> impl IntoElement {
    div()
        .h(px(56.))
        .px_4()
        .flex()
        .items_center()
        .gap_2()
        .children(["Mute", "Deafen", "Share", "Stats", "Leave"].map(|label| {
            div()
                .px_3()
                .py_1()
                .rounded_md()
                .bg(rgb(0x404249))
                .child(label)
        }))
        .child(div().flex_1())
        .child(div().text_xs().text_color(rgb(0x949ba4)).child(stats))
}
