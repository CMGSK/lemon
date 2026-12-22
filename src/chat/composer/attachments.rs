use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputGroupAddon, InputGroupAddonAlignment};
use gpui_kit::*;

use super::Composer;
use crate::chat::clipboard;
use crate::chat::draft_attachment::DraftAttachment;
use crate::files::{FileFilter, FilePicker};
use lemon_components::button::IconButton;

#[derive(Clone, Copy)]
pub(super) enum AttachmentPicker {
    Media,
    Files,
}

pub(super) enum AttachmentSelection {
    Picker(AttachmentPicker),
    Paths(Vec<PathBuf>),
    ClipboardImages(Vec<Image>),
}

enum AttachmentBatch {
    Files {
        paths: Vec<PathBuf>,
        media_only: bool,
    },
    Images(Vec<Image>),
}

impl AttachmentPicker {
    fn id(self) -> &'static str {
        match self {
            Self::Media => "attach-media",
            Self::Files => "attach-files",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Media => "Attach media",
            Self::Files => "Attach files",
        }
    }

    async fn select(self, staged: usize, max_count: usize) -> anyhow::Result<Vec<PathBuf>> {
        let remaining = max_count.saturating_sub(staged);
        check_attachment_count(1, remaining, max_count)?;
        let filter = matches!(self, Self::Media).then_some(FileFilter {
            name: "Media",
            mime_types: &["image/*", "video/*"],
            globs: &[],
        });
        let paths = FilePicker {
            title: "Open File",
            accept: self.label(),
            filter,
        }
        .pick()
        .await?;
        check_attachment_count(paths.len(), remaining, max_count)?;
        Ok(paths)
    }
}

impl AttachmentSelection {
    async fn read(self, staged: usize, max_count: usize) -> anyhow::Result<AttachmentBatch> {
        let remaining = max_count.saturating_sub(staged);
        match self {
            Self::Picker(picker) => Ok(AttachmentBatch::Files {
                paths: picker.select(staged, max_count).await?,
                media_only: matches!(picker, AttachmentPicker::Media),
            }),
            Self::Paths(paths) => {
                check_attachment_count(paths.len(), remaining, max_count)?;
                Ok(AttachmentBatch::Files {
                    paths,
                    media_only: false,
                })
            }
            Self::ClipboardImages(images) => {
                check_attachment_count(images.len(), remaining, max_count)?;
                Ok(AttachmentBatch::Images(images))
            }
        }
    }
}

impl AttachmentBatch {
    fn load(self, first_id: usize, max_file_size: u64) -> anyhow::Result<Vec<DraftAttachment>> {
        match self {
            Self::Files { paths, media_only } => paths
                .iter()
                .enumerate()
                .map(|(index, path)| {
                    let file = DraftAttachment::load(first_id + index, path, max_file_size)?;
                    anyhow::ensure!(
                        !media_only
                            || file.thumbnail.is_some()
                            || file.upload.content_type.starts_with("image/")
                            || file.upload.content_type.starts_with("video/"),
                        "{} is not media",
                        file.upload.filename
                    );
                    Ok(file)
                })
                .collect(),
            Self::Images(images) => images
                .into_iter()
                .enumerate()
                .map(|(index, image)| {
                    DraftAttachment::from_image(first_id + index, image, max_file_size)
                })
                .collect(),
        }
    }
}

impl Composer {
    pub(super) fn picker_button(
        &self,
        picker: AttachmentPicker,
        cx: &mut Context<Self>,
    ) -> IconButton {
        let icon = match picker {
            AttachmentPicker::Media => IconName::Image,
            AttachmentPicker::Files => IconName::Plus,
        };
        IconButton::new(picker.id(), icon, picker.label())
            .disabled(self.attachment_task_pending())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.add_attachments(AttachmentSelection::Picker(picker), window, cx);
            }))
    }

    pub(super) fn attachment_task_pending(&self) -> bool {
        self.adding_attachments.is_some() || self.checking_attachments.is_some()
    }

    pub(super) fn paste_attachments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input.read(cx).focus_handle(cx).is_focused(window)
            || self.checking_attachments.is_some()
        {
            return;
        }

        if let Some(paths) = clipboard::copied_paths() {
            cx.stop_propagation();
            if !paths.is_empty() {
                self.add_attachments(AttachmentSelection::Paths(paths), window, cx);
            }
            return;
        }

        let Some(clipboard) = cx.read_from_clipboard() else {
            return;
        };
        let images: Vec<_> = clipboard
            .entries
            .into_iter()
            .filter_map(|entry| match entry {
                ClipboardEntry::Image(image) => Some(image),
                _ => None,
            })
            .collect();
        if !images.is_empty() {
            cx.stop_propagation();
            self.add_attachments(AttachmentSelection::ClipboardImages(images), window, cx);
        }
    }

    fn add_attachments(
        &mut self,
        selection: AttachmentSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.attachment_task_pending() {
            return;
        }
        let staged = self.attachments.len();
        let limits = self.limits;
        let executor = cx.background_executor().clone();
        let first_id = self.next_attachment_id;
        self.attachment_error = None;
        let restore_focus = !matches!(selection, AttachmentSelection::ClipboardImages(_));
        self.adding_attachments = Some(cx.spawn_in(window, async move |view, cx| {
            let result = async move {
                let batch = selection.read(staged, limits.max_count).await?;
                executor
                    .spawn(async move { batch.load(first_id, limits.max_file_size) })
                    .await
            }
            .await;
            view.update_in(cx, |this, window, cx| {
                this.adding_attachments = None;
                match result {
                    Ok(attachments) => {
                        this.next_attachment_id += attachments.len();
                        this.land(&attachments, cx);
                        this.attachments.extend(attachments);
                    }
                    Err(error) => {
                        this.dropped_at = None;
                        this.attachment_error = Some(format!("{error:#}").into());
                    }
                }
                if restore_focus {
                    this.focus(window, cx);
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub fn drop_files(
        &mut self,
        paths: Vec<PathBuf>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files_dragged = false;
        if !paths.is_empty() && !self.attachment_task_pending() {
            self.dropped_at = self.tray.read(cx).bounds.get().map(|tray| {
                (
                    f32::from(at.x - tray.left()),
                    f32::from(at.y - tray.bottom()),
                )
            });
            self.add_attachments(AttachmentSelection::Paths(paths), window, cx);
        }
        cx.notify();
    }

    fn land(&mut self, files: &[DraftAttachment], cx: &mut Context<Self>) {
        let dropped_at = self.dropped_at.take();
        self.tray.update(cx, |tray, cx| {
            for file in files {
                match dropped_at {
                    Some((x, y)) => tray.tray.drop_at(file.id, x, y),
                    None => tray.tray.drop_in(file.id),
                }
            }
            cx.notify();
        });
    }

    pub(super) fn remove_attachment(
        &mut self,
        id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.checking_attachments.is_some() {
            return;
        }
        if let Some(index) = self.attachments.iter().position(|file| file.id == id) {
            let removed = self.attachments.remove(index);
            self.tray.update(cx, |tray, cx| {
                tray.leaving.push(removed);
                tray.tray.remove(id);
                cx.notify();
            });
            self.attachment_error = None;
            self.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn render_attachments(&self) -> InputGroupAddon {
        InputGroupAddon::new("composer-attachments")
            .align(InputGroupAddonAlignment::BlockStart)
            .child(self.tray.clone())
    }
}

fn check_attachment_count(count: usize, remaining: usize, max_count: usize) -> anyhow::Result<()> {
    anyhow::ensure!(
        count <= remaining,
        "You can attach up to {max_count} files per message."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Image, ImageFormat};

    use super::{AttachmentPicker, AttachmentSelection};
    use crate::chat::draft_attachment::DraftAttachment;
    use fluxer_model::AttachmentLimits;

    #[test]
    fn both_pickers_enforce_the_instance_count_limit_before_opening() {
        for picker in [AttachmentPicker::Media, AttachmentPicker::Files] {
            let error = futures::executor::block_on(picker.select(3, 3)).unwrap_err();
            assert_eq!(
                error.to_string(),
                "You can attach up to 3 files per message."
            );
        }
    }

    #[test]
    fn stages_copied_non_image_files_without_decoding_them() {
        let directory = tempfile::tempdir().unwrap();
        let files: [(&str, &[u8], &str); 4] = [
            ("notes.txt", b"some notes", "text/plain"),
            ("document.pdf", b"%PDF-1.7", "application/pdf"),
            ("payload.bin", b"\x00\xff", "application/octet-stream"),
            ("README", b"no extension", "application/octet-stream"),
        ];
        let paths: Vec<_> = files
            .iter()
            .map(|(name, bytes, _)| {
                let path = directory.path().join(name);
                std::fs::write(&path, bytes).unwrap();
                path
            })
            .collect();
        let too_many = AttachmentSelection::Paths(paths.clone());
        assert!(futures::executor::block_on(too_many.read(1, paths.len())).is_err());
        let selection = AttachmentSelection::Paths(paths);
        let batch = futures::executor::block_on(selection.read(0, files.len())).unwrap();
        let attachments = batch
            .load(0, AttachmentLimits::default().max_file_size)
            .unwrap();
        assert_eq!(attachments.len(), files.len());
        for (attachment, (name, bytes, content_type)) in attachments.iter().zip(files) {
            assert!(attachment.thumbnail.is_none());
            assert_eq!(attachment.upload.filename, name);
            assert_eq!(attachment.upload.content_type, content_type);
            assert_eq!(attachment.upload.size(), bytes.len() as u64);
        }
    }

    #[test]
    fn stages_a_fileless_clipboard_image_with_a_thumbnail_and_upload_metadata() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let bytes = png.into_inner();
        let size = bytes.len() as u64;
        let image = Image {
            format: ImageFormat::Png,
            bytes,
            id: 0,
        };
        assert!(DraftAttachment::from_image(0, image.clone(), size - 1).is_err());
        let selection = AttachmentSelection::ClipboardImages(vec![image]);
        let batch = futures::executor::block_on(selection.read(1, 2)).unwrap();
        let attachments = batch.load(0, size).unwrap();
        let attachment = &attachments[0];
        assert!(attachment.thumbnail.is_some());
        assert_eq!(attachment.upload.filename, "clipboard.png");
        assert_eq!(attachment.upload.content_type, "image/png");
        assert_eq!(attachment.upload.size(), size);
    }
}
