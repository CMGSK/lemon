use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::*;

use super::Composer;
use crate::chat::attachment_tray::{Tile, TrayBounds, Well, attachment_tray};
use crate::chat::draft_attachment::DraftAttachment;
use crate::chat::tray_physics::Tray;
use lemon_components::button::IconButton;

pub(super) struct AttachmentTray {
    pub(super) composer: WeakEntity<Composer>,
    pub(super) tray: Tray,
    pub(super) leaving: Vec<DraftAttachment>,
    pub(super) bounds: TrayBounds,
    pub(super) last_frame: Option<Instant>,
}

impl AttachmentTray {
    pub(super) fn new(composer: WeakEntity<Composer>, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            for thumbnail in this.leaving.drain(..).filter_map(|file| file.thumbnail) {
                cx.drop_image(thumbnail, None);
            }
        })
        .detach();
        Self {
            composer,
            tray: Tray::new(),
            leaving: Vec::new(),
            bounds: TrayBounds::default(),
            last_frame: None,
        }
    }

    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tray) = self.bounds.get() {
            self.tray.set_width(f32::from(tray.size.width));
        }
        if !self.tray.is_moving() {
            self.last_frame = None;
            return;
        }
        let was_empty = self.tray.is_empty();
        if cx.reduce_motion() {
            for _ in 0..180 {
                if !self.tray.is_moving() {
                    break;
                }
                for id in self.tray.step(1. / 30.) {
                    if let Some(index) = self.leaving.iter().position(|file| file.id == id)
                        && let Some(thumbnail) = self.leaving.remove(index).thumbnail
                    {
                        cx.drop_image(thumbnail, Some(window));
                    }
                }
            }
            self.last_frame = None;
            if !was_empty && self.tray.is_empty() {
                let composer = self.composer.clone();
                cx.defer(move |cx| {
                    let _ = composer.update(cx, |_, cx| cx.notify());
                });
            }
            return;
        }
        let now = Instant::now();
        let dt = self
            .last_frame
            .map_or(0., |last| (now - last).as_secs_f32());
        self.last_frame = Some(now);
        for id in self.tray.step(dt) {
            if let Some(index) = self.leaving.iter().position(|file| file.id == id)
                && let Some(thumbnail) = self.leaving.remove(index).thumbnail
            {
                cx.drop_image(thumbnail, Some(window));
            }
        }
        if self.tray.is_moving() {
            window.request_animation_frame();
        } else {
            self.last_frame = None;
            if !was_empty && self.tray.is_empty() {
                let composer = self.composer.clone();
                cx.defer(move |cx| {
                    let _ = composer.update(cx, |_, cx| cx.notify());
                });
            }
        }
    }
}

impl Render for AttachmentTray {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.advance(window, cx);
        let Some(composer_entity) = self.composer.upgrade() else {
            return Empty.into_any_element();
        };
        let composer = composer_entity.read(cx);
        let disabled = composer.checking_attachments.is_some();
        let composer_weak = self.composer.clone();
        let tiles = self
            .tray
            .poses()
            .filter_map(|pose| {
                let staying = composer.attachments.iter().find(|file| file.id == pose.id);
                let file =
                    staying.or_else(|| self.leaving.iter().find(|file| file.id == pose.id))?;
                let remove = staying.map(|file| {
                    let id = file.id;
                    let label = format!("Remove {}", file.upload.filename);
                    let composer_weak = composer_weak.clone();
                    IconButton::new(
                        ("remove-attachment", id),
                        IconName::Close,
                        file.error.clone().unwrap_or_else(|| label.into()),
                    )
                    .tile()
                    .small()
                    .disabled(disabled)
                    .on_click(move |_, window, cx| {
                        let _ = composer_weak
                            .update(cx, |this, cx| this.remove_attachment(id, window, cx));
                    })
                    .into_any_element()
                });
                Some(Tile {
                    pose,
                    preview: file.preview(),
                    failed: file.error.is_some(),
                    remove,
                })
            })
            .collect();
        let well = (composer.files_dragged || composer.dropped_at.is_some()).then(|| Well {
            left: self.tray.next_slot(),
            hint: composer.attachments.is_empty(),
        });
        attachment_tray(tiles, well, self.bounds.clone(), cx).into_any_element()
    }
}
