mod door;
mod tile;

use std::collections::HashMap;
use std::sync::Arc;

use futures::StreamExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::*;

use crate::runtime::{RUNTIME, spawn_cancellable};
use crate::stream::quality::Knob;
use lemon_components::button::Button;
use lemon_components::choice::Segmented;
use lemon_components::dialog::Dialog;
use lemon_components::feedback::Note;
use lemon_components::overlay::{Appear, OverlayCloseRequested, Popup};
use lemon_video::{CaptureSource, CaptureSources, CaptureTarget, StreamQuality};

pub(crate) use door::ShareDoor;
use tile::SourceTile;

const WIDTH: Pixels = px(760.);
const LIST_HEIGHT: Pixels = px(380.);
const COLUMNS: u16 = 3;
const PICTURE_SIDE: u32 = 480;
const PICTURES_AT_ONCE: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Applications,
    Screens,
}

pub(crate) struct SourcePicked(pub(crate) CaptureTarget);

pub(crate) struct SharePicker {
    quality: StreamQuality,
    focus: FocusHandle,
    appear: Appear,
    scroll: ScrollHandle,
    tab: Tab,
    sources: Option<CaptureSources>,
    pictures: HashMap<CaptureTarget, Arc<RenderImage>>,
    picked: Option<CaptureTarget>,
    _loading: Task<()>,
}

impl EventEmitter<OverlayCloseRequested> for SharePicker {}
impl EventEmitter<SourcePicked> for SharePicker {}

impl SharePicker {
    pub(crate) fn new(
        quality: StreamQuality,
        Popup { focus, appear }: Popup,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this, cx| {
            for (_, picture) in this.pictures.drain() {
                cx.drop_image(picture, None);
            }
        })
        .detach();
        Self {
            quality,
            focus,
            appear,
            scroll: ScrollHandle::new(),
            tab: Tab::Applications,
            sources: None,
            pictures: HashMap::new(),
            picked: None,
            _loading: cx.spawn(async move |this, cx| Self::load(this, cx).await),
        }
    }

    async fn load(this: WeakEntity<Self>, cx: &mut AsyncApp) {
        let listed = RUNTIME.spawn_blocking(lemon_video::sources).await;
        let sources = match listed {
            Ok(Ok(sources)) => sources,
            Ok(Err(error)) => {
                eprintln!("voice: couldn't list windows to share: {error:#}");
                this.update(cx, |this, cx| this.share(CaptureTarget::Ask, cx))
                    .ok();
                return;
            }
            Err(_) => return,
        };
        let targets: Vec<_> = sources
            .windows
            .iter()
            .chain(&sources.screens)
            .map(|source| source.target.clone())
            .collect();
        let listed = this.update(cx, |this, cx| {
            this.sources = Some(sources);
            cx.notify();
        });
        if listed.is_err() {
            return;
        }
        let mut pictures = futures::stream::iter(targets)
            .map(|target| {
                spawn_cancellable(async move {
                    let picture = lemon_video::snapshot(target.clone(), PICTURE_SIDE).await?;
                    Some((target, RenderImage::new([image::Frame::new(picture)])))
                })
            })
            .buffer_unordered(PICTURES_AT_ONCE);
        while let Some(picture) = pictures.next().await {
            let Ok(Some((target, picture))) = picture else {
                continue;
            };
            let shown = this.update(cx, |this, cx| {
                this.pictures.insert(target, Arc::new(picture));
                cx.notify();
            });
            if shown.is_err() {
                return;
            }
        }
    }

    fn share(&self, target: CaptureTarget, cx: &mut Context<Self>) {
        cx.emit(SourcePicked(target));
        cx.emit(OverlayCloseRequested);
    }

    fn share_picked(&self, cx: &mut Context<Self>) {
        if let Some(target) = self.picked.clone() {
            self.share(target, cx);
        }
    }

    fn shown(&self) -> &[CaptureSource] {
        match (&self.sources, self.tab) {
            (None, _) => &[],
            (Some(sources), Tab::Applications) => &sources.windows,
            (Some(sources), Tab::Screens) => &sources.screens,
        }
    }

    fn tiles(&self, cx: &Context<Self>) -> Vec<SourceTile> {
        self.shown()
            .iter()
            .enumerate()
            .map(|(index, source)| {
                let target = source.target.clone();
                let pick = cx.listener(move |this, twice: &bool, _, cx| {
                    this.picked = Some(target.clone());
                    if *twice {
                        this.share_picked(cx);
                    }
                    cx.notify();
                });
                SourceTile {
                    index,
                    source: source.clone(),
                    picture: self.pictures.get(&source.target).cloned(),
                    icon: match self.tab {
                        Tab::Applications => IconName::AppWindow,
                        Tab::Screens => IconName::Monitor,
                    },
                    picked: self.picked.as_ref() == Some(&source.target),
                    on_pick: Box::new(move |twice, window, cx| pick(&twice, window, cx)),
                }
            })
            .collect()
    }
}

impl Render for SharePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.appear.progress(window, cx);
        let quality = [Knob::Resolution, Knob::FrameRate, Knob::Encoder]
            .map(|knob| knob.value(self.quality))
            .join(" · ");
        let (this, confirm) = (cx.weak_entity(), cx.weak_entity());
        let select = cx.listener(|this, tab: &Tab, _, cx| {
            this.tab = *tab;
            this.picked = None;
            cx.notify();
        });
        let tabs = Segmented::new(
            "share-tabs",
            [
                (Tab::Applications, "Applications"),
                (Tab::Screens, "Screens"),
            ],
            self.tab,
        )
        .full_width()
        .on_select(move |tab, window, cx| select(&tab, window, cx));
        let empty = (self.sources.is_some() && self.shown().is_empty())
            .then(|| Note::new("No windows are open."));
        let list = div().w_full().min_h(LIST_HEIGHT).children(empty).child(
            div()
                .grid()
                .grid_cols(COLUMNS)
                .gap(px(10.))
                .children(self.tiles(cx)),
        );
        let dialog = Dialog::new(
            "share-picker",
            "Share your screen",
            &self.focus,
            shown,
            move |_, cx| {
                this.update(cx, |_, cx| cx.emit(OverlayCloseRequested)).ok();
            },
        )
        .closing(self.appear.leaving())
        .description(quality)
        .width(WIDTH)
        .scroll(&self.scroll)
        .child(h_flex().w_full().child(tabs))
        .child(list)
        .action(
            Button::new("share-system", "Use system picker")
                .on_click(cx.listener(|this, _, _, cx| this.share(CaptureTarget::Ask, cx))),
        )
        .action(
            Button::new("share-start", "Share")
                .icon(IconName::ScreenShare)
                .primary()
                .disabled(self.picked.is_none())
                .on_click(cx.listener(|this, _, _, cx| this.share_picked(cx))),
        )
        .on_confirm(move |_, cx| {
            confirm.update(cx, |this, cx| this.share_picked(cx)).ok();
        });
        deferred(dialog).with_priority(1)
    }
}
