use std::fs::File;
use std::io::{BufRead, BufReader, Cursor, Seek};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Enter, Escape, IndentInline, InputEvent, InputGroup, InputGroupAddon, InputGroupAddonAlignment,
    MoveDown, MoveUp, Paste, TextDecoration, Textarea, TextareaState,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, FocusableExt as _, IconName, Sizable as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::clipboard;
use super::mention::Named;
use super::mention_completion::MentionCompletion;
use super::mention_picker::MentionPicker;
use super::mention_query::{Query, active_query};
use super::mention_target::MentionTarget;
use crate::api::{AttachmentLimits, AttachmentUpload, Media, MembersChunk};
use crate::design::surface::{Tip as _, icon_button, plain_button};
use crate::design::tokens::{BAR_HEIGHT, GUTTER, Tokens};
use crate::link_rewrite::rewrite;
use crate::markup::link;
use crate::runtime::spawn_request;
use crate::settings::AppSettings;

pub struct Composer {
    input: Entity<TextareaState>,
    attachments: Vec<DraftAttachment>,
    limits: AttachmentLimits,
    next_attachment_id: usize,
    adding_attachments: Option<Task<()>>,
    checking_attachments: Option<Task<()>>,
    attachment_error: Option<SharedString>,
    mentions: Option<Mentions>,
    /// Whether there is text to send, which lights the send button.
    filled: bool,
    _input_events: Subscription,
}

struct Mentions {
    completion: Entity<MentionCompletion>,
    scroll: ScrollHandle,
    _changed: Subscription,
}

impl Mentions {
    fn reveal_selected(&self, cx: &App) {
        self.scroll
            .scroll_to_item(self.completion.read(cx).selected());
    }
}

struct DraftAttachment {
    id: usize,
    upload: AttachmentUpload,
    thumbnail: Option<Arc<RenderImage>>,
    error: Option<SharedString>,
}

#[derive(Clone, Copy)]
enum AttachmentPicker {
    Media,
    Files,
}

enum AttachmentSelection {
    Picker(AttachmentPicker),
    ClipboardFiles(Vec<PathBuf>),
    ClipboardImages(Vec<Image>),
}

enum AttachmentBatch {
    Files {
        paths: Vec<PathBuf>,
        media_only: bool,
    },
    Images(Vec<Image>),
}

#[derive(Clone)]
pub struct Submit {
    pub text: SharedString,
    pub uploads: Vec<AttachmentUpload>,
    /// The users its pills named, so it reads the same while it sends.
    pub mentioned: Vec<Named>,
}

impl EventEmitter<Submit> for Composer {}

const MAX_ROWS: usize = 10;
const BYTES_PER_MB: u64 = 1024 * 1024;
const THUMBNAIL_SIZE: u32 = 144;

impl Composer {
    pub fn new(
        placeholder: impl Into<SharedString>,
        limits: AttachmentLimits,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, MAX_ROWS)
                .submit_on_enter(true)
                .placeholder(placeholder)
        });
        let input_events = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { shift: false, .. } => this.submit(window, cx),
                InputEvent::Change => {
                    let filled = !this.input.read(cx).value().trim().is_empty();
                    let filled_changed = std::mem::replace(&mut this.filled, filled) != filled;
                    if this.attachment_error.take().is_some() || filled_changed {
                        cx.notify();
                    }
                    this.find_mention_query(cx);
                    this.color_links(cx);
                }
                _ => {}
            },
        );
        cx.on_release(|this, cx| {
            for thumbnail in this.attachments.drain(..).filter_map(|file| file.thumbnail) {
                cx.drop_image(thumbnail, None);
            }
        })
        .detach();
        Self {
            input,
            attachments: Vec::new(),
            limits,
            next_attachment_id: 0,
            adding_attachments: None,
            checking_attachments: None,
            attachment_error: None,
            mentions: None,
            filled: false,
            _input_events: input_events,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Suggests whom to mention while an `@query` is typed.
    pub fn suggest_mentions(
        &mut self,
        completion: Entity<MentionCompletion>,
        cx: &mut Context<Self>,
    ) {
        self.mentions = Some(Mentions {
            _changed: cx.observe(&completion, |_, _, cx| cx.notify()),
            completion,
            scroll: ScrollHandle::new(),
        });
    }

    pub fn members_found(&self, chunk: MembersChunk, media: &Media, cx: &mut Context<Self>) {
        if let Some(mentions) = &self.mentions {
            mentions.completion.update(cx, |completion, cx| {
                completion.members_found(chunk, media, cx)
            });
        }
    }

    fn find_mention_query(&self, cx: &mut Context<Self>) {
        let Some(mentions) = &self.mentions else {
            return;
        };
        let input = self.input.read(cx);
        let pills: Vec<_> = input.tokens().iter().map(|pill| pill.range()).collect();
        let query = active_query(&input.value(), input.cursor(), &pills);
        mentions
            .completion
            .update(cx, |completion, cx| completion.query_changed(query, cx));
        mentions.reveal_selected(cx);
    }

    /// Tints the draft's links the color they take once sent.
    fn color_links(&self, cx: &mut Context<Self>) {
        let style = HighlightStyle {
            color: Some(Tokens::get(cx).link),
            ..Default::default()
        };
        self.input.update(cx, |input, cx| {
            let links = link::ranges(&input.value())
                .into_iter()
                .map(|range| TextDecoration::new(range, style))
                .collect();
            input.set_decorations(links, cx);
        });
    }

    /// The open picker, which takes the keys it handles from the input.
    fn open_mentions(&self, cx: &App) -> Option<&Mentions> {
        self.mentions
            .as_ref()
            .filter(|mentions| mentions.completion.read(cx).is_open())
    }

    fn move_mention_selection(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(mentions) = self.open_mentions(cx) {
            cx.stop_propagation();
            mentions
                .completion
                .update(cx, |completion, cx| completion.move_selection(by, cx));
            mentions.reveal_selected(cx);
        }
    }

    fn accept_selected_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mentions) = self.open_mentions(cx) {
            cx.stop_propagation();
            let selected = mentions.completion.read(cx).selected();
            self.accept_mention(selected, window, cx);
        }
    }

    fn dismiss_mentions(&mut self, cx: &mut Context<Self>) {
        if let Some(mentions) = self.open_mentions(cx) {
            cx.stop_propagation();
            mentions
                .completion
                .update(cx, |completion, cx| completion.dismiss(cx));
        }
    }

    fn accept_mention(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mentions) = &self.mentions else {
            return;
        };
        let Some((query, target)) = mentions
            .completion
            .update(cx, |completion, cx| completion.accept(index, cx))
        else {
            return;
        };
        self.input.update(cx, |input, cx| {
            insert_mention(input, query, &target, window, cx)
        });
        self.focus(window, cx);
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.attachment_task_pending() {
            return;
        }
        if self.attachments.is_empty() {
            if !self.input.read(cx).value().trim().is_empty() {
                self.submit_draft(window, cx);
            }
            return;
        }

        let uploads: Vec<_> = self
            .attachments
            .iter()
            .map(|file| file.upload.clone())
            .collect();
        self.attachment_error = None;
        self.checking_attachments = Some(spawn_request(
            window,
            cx,
            async move {
                Ok(futures::future::join_all(
                    uploads
                        .iter()
                        .map(|upload| async move { upload.validate_for_upload().await.err() }),
                )
                .await)
            },
            |this, result, window, cx| {
                this.checking_attachments = None;
                match result {
                    Ok(errors) => {
                        for (file, error) in this.attachments.iter_mut().zip(errors) {
                            file.error = error.map(|error| error.to_string().into());
                        }
                        this.attachment_error =
                            this.attachments.iter().find_map(|file| file.error.clone());
                        if this.attachment_error.is_none() {
                            this.submit_draft(window, cx);
                        }
                    }
                    Err(error) => this.attachment_error = Some(error.to_string().into()),
                }
                cx.notify();
            },
        ));
        cx.notify();
    }

    fn submit_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        let value = input.value();
        let mentioned = input
            .tokens()
            .iter()
            .filter_map(|pill| Named::pill(pill.token().text(), pill.token().label()))
            .collect();
        let uploads = self
            .attachments
            .drain(..)
            .map(|file| {
                if let Some(thumbnail) = file.thumbnail {
                    cx.drop_image(thumbnail, Some(window));
                }
                file.upload
            })
            .collect();
        cx.emit(Submit {
            text: rewrite(value.trim(), &AppSettings::get(cx).links).into(),
            uploads,
            mentioned,
        });
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.attachment_error = None;
        cx.notify();
    }

    fn picker_button(&self, picker: AttachmentPicker, cx: &mut Context<Self>) -> Stateful<Div> {
        let icon = match picker {
            AttachmentPicker::Media => gpui_kit::assets::IconName::Image,
            AttachmentPicker::Files => gpui_kit::assets::IconName::CirclePlus,
        };
        icon_button(picker.id(), icon, cx)
            .tip(picker.label())
            .when(self.attachment_task_pending(), |button| button.opacity(0.4))
            .on_click(cx.listener(move |this, _, window, cx| {
                if !this.attachment_task_pending() {
                    this.add_attachments(AttachmentSelection::Picker(picker), window, cx);
                }
            }))
    }

    fn attachment_task_pending(&self) -> bool {
        self.adding_attachments.is_some() || self.checking_attachments.is_some()
    }

    fn paste_attachments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input.read(cx).focus_handle(cx).is_focused(window)
            || self.checking_attachments.is_some()
        {
            return;
        }

        if let Some(paths) = clipboard::copied_paths() {
            cx.stop_propagation();
            if !paths.is_empty() {
                self.add_attachments(AttachmentSelection::ClipboardFiles(paths), window, cx);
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
        let restore_focus = matches!(selection, AttachmentSelection::Picker(_));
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
                        this.attachments.extend(attachments);
                    }
                    Err(error) => this.attachment_error = Some(format!("{error:#}").into()),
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

    fn remove_attachment(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.checking_attachments.is_some() {
            return;
        }
        if let Some(index) = self.attachments.iter().position(|file| file.id == id) {
            if let Some(thumbnail) = self.attachments.remove(index).thumbnail {
                cx.drop_image(thumbnail, Some(window));
            }
            self.attachment_error = None;
            self.focus(window, cx);
            cx.notify();
        }
    }

    fn render_attachments(&self, cx: &mut Context<Self>) -> InputGroupAddon {
        InputGroupAddon::new("composer-attachments")
            .align(InputGroupAddonAlignment::BlockStart)
            .child(
                h_flex()
                    .id("composer-thumbnails")
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .overflow_x_scroll()
                    .children(self.attachments.iter().map(|file| {
                        let id = file.id;
                        let label = format!("Remove {}", file.upload.filename);
                        div()
                            .id(("draft-attachment", id))
                            .relative()
                            .flex_none()
                            .size(px(72.))
                            .overflow_hidden()
                            .rounded(Tokens::get(cx).radius(6.))
                            .bg(cx.theme().muted)
                            .child(file.preview())
                            .when(file.error.is_some(), |tile| {
                                tile.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .rounded(Tokens::get(cx).radius(6.))
                                        .border_2()
                                        .border_color(cx.theme().danger),
                                )
                            })
                            .child(
                                div().absolute().top_1().right_1().child(
                                    Button::new("remove-attachment")
                                        .secondary()
                                        .xsmall()
                                        .icon(IconName::Close)
                                        .accessibility_label(label.clone())
                                        .tooltip(file.error.clone().unwrap_or_else(|| label.into()))
                                        .disabled(self.checking_attachments.is_some())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.remove_attachment(id, window, cx);
                                        })),
                                ),
                            )
                    })),
            )
    }
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (raised, shadow) = (t.raised, t.float_shadow());
        let (accent, accent_ink) = (t.accent, t.accent_ink);
        let (card_r, ctrl_r) = (t.card_radius(), t.control_radius());
        let ready = self.filled || !self.attachments.is_empty();
        let input = InputGroup::new("composer-input")
            .rounded(card_r)
            .border_0()
            .focus_ring(false)
            .min_h(px(BAR_HEIGHT))
            .justify_center()
            .px(px(12.))
            .py(px(6.))
            .bg(raised)
            .shadow(shadow)
            .readonly(self.checking_attachments.is_some())
            .input(Textarea::new(&self.input).min_h_0())
            .addon(
                InputGroupAddon::new("composer-attach")
                    .align(InputGroupAddonAlignment::InlineStart)
                    .child(self.picker_button(AttachmentPicker::Files, cx)),
            )
            .addon(
                InputGroupAddon::new("composer-actions")
                    .align(InputGroupAddonAlignment::InlineEnd)
                    .child(self.picker_button(AttachmentPicker::Media, cx))
                    .child(
                        icon_button("mention", gpui_kit::assets::IconName::AtSign, cx)
                            .tip("Mention someone")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.input
                                    .update(cx, |input, cx| input.insert("@", window, cx));
                                this.focus(window, cx);
                            })),
                    )
                    // Only there when there is something to send; Enter sends too.
                    .when(ready, |actions| {
                        actions.child(
                            plain_button("send", gpui_kit::assets::IconName::ArrowUp, cx)
                                .ml(px(2.))
                                .rounded(ctrl_r)
                                .bg(accent)
                                .text_color(accent_ink)
                                .tip("Send")
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.submit(window, cx)),
                                ),
                        )
                    }),
            )
            .when(!self.attachments.is_empty(), |input| {
                input.addon(self.render_attachments(cx))
            });
        let picker = self.open_mentions(cx).map(|mentions| {
            let completion = mentions.completion.read(cx);
            let view = cx.entity().downgrade();
            MentionPicker::new(
                completion.suggestions().to_vec(),
                completion.selected(),
                mentions.scroll.clone(),
                move |index, window, cx| {
                    view.update(cx, |this, cx| this.accept_mention(index, window, cx))
                        .ok();
                },
            )
        });
        let input = div()
            .relative()
            // GPUI leaves focus where it was when a click lands on something
            // that can't take it, so let go of it ourselves. A click on the
            // mention picker lands outside too, and accepting refocuses.
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                if this.input.read(cx).focus_handle(cx).is_focused(window) {
                    window.blur(cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Paste, window, cx| {
                this.paste_attachments(window, cx);
            }))
            .capture_action(
                cx.listener(|this, _: &MoveUp, _, cx| this.move_mention_selection(-1, cx)),
            )
            .capture_action(
                cx.listener(|this, _: &MoveDown, _, cx| this.move_mention_selection(1, cx)),
            )
            .capture_action(cx.listener(|this, enter: &Enter, window, cx| {
                if !enter.secondary && !enter.shift {
                    this.accept_selected_mention(window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                this.accept_selected_mention(window, cx)
            }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| this.dismiss_mentions(cx)))
            .child(input)
            .children(picker);
        v_flex()
            .w_full()
            .px(px(GUTTER))
            .pb(px(GUTTER))
            .gap_1()
            .child(input)
            .when_some(self.attachment_error.clone(), |this, error| {
                this.child(div().text_xs().text_color(cx.theme().danger).child(error))
            })
    }
}

/// Replaces the `@query` with the mention and a space to type on after.
fn insert_mention(
    input: &mut TextareaState,
    query: Query,
    target: &MentionTarget,
    window: &mut Window,
    cx: &mut Context<TextareaState>,
) {
    match target.inline_token() {
        Some(token) => {
            let end = query.range.start + token.text().len();
            if input
                .replace_range_with_token(query.range, token, window, cx)
                .is_err()
            {
                return;
            }
            input.set_selected_range(end..end, cx);
        }
        None => {
            input.set_selected_range(query.range, cx);
            input.replace(target.wire(), window, cx);
        }
    }
    input.insert(" ", window, cx);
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
        use ashpd::desktop::file_chooser::{FileFilter, OpenFileRequest};

        let remaining = max_count.saturating_sub(staged);
        check_attachment_count(1, remaining, max_count)?;

        let mut request = OpenFileRequest::default()
            .title("Open File")
            .accept_label(self.label())
            .modal(true)
            .multiple(true);
        if matches!(self, Self::Media) {
            request = request.filter(
                FileFilter::new("Media")
                    .mimetype("image/*")
                    .mimetype("video/*"),
            );
        }
        let request = request
            .send()
            .await
            .context("Couldn't open the file picker")?;
        let selection = match request.response() {
            Ok(selection) => selection,
            // GPUI also treats an unsuccessful portal response as dismissal.
            Err(ashpd::Error::Response(_)) => return Ok(Vec::new()),
            Err(error) => return Err(error).context("Couldn't select files"),
        };
        let paths: Vec<_> = selection
            .uris()
            .iter()
            .filter_map(|uri| reqwest::Url::parse(uri.as_str()).ok()?.to_file_path().ok())
            .collect();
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
            Self::ClipboardFiles(paths) => {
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
                    // Picker filters are advisory.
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

fn check_attachment_count(count: usize, remaining: usize, max_count: usize) -> anyhow::Result<()> {
    anyhow::ensure!(
        count <= remaining,
        "You can attach up to {max_count} files per message."
    );
    Ok(())
}

impl DraftAttachment {
    fn load(id: usize, path: &Path, max_file_size: u64) -> anyhow::Result<Self> {
        let filename = path
            .file_name()
            .context("The selected file has no filename")?
            .to_string_lossy()
            .into_owned();
        // Check before opening so a copied named pipe cannot block staging.
        let metadata =
            std::fs::metadata(path).with_context(|| format!("Couldn't open {filename}"))?;
        anyhow::ensure!(metadata.is_file(), "{filename} is not a regular file");
        let file = File::open(path).with_context(|| format!("Couldn't open {filename}"))?;
        let metadata = file
            .metadata()
            .with_context(|| format!("Couldn't check the size of {filename}"))?;
        anyhow::ensure!(metadata.is_file(), "{filename} is not a regular file");
        Self::check_size(&filename, metadata.len(), max_file_size)?;

        let reader = image::ImageReader::new(BufReader::new(file))
            .with_guessed_format()
            .with_context(|| format!("Couldn't read {filename}"))?;
        let format = reader.format();
        let thumbnail = format.and_then(|_| Self::image_thumbnail(reader));
        let content_type = format
            .map(|format| format.to_mime_type())
            .or_else(|| mime_guess::from_path(path).first_raw())
            .unwrap_or("application/octet-stream");
        Ok(Self {
            id,
            upload: AttachmentUpload::new(filename, content_type, path.to_path_buf(), &metadata),
            thumbnail,
            error: None,
        })
    }

    fn from_image(id: usize, image: Image, max_file_size: u64) -> anyhow::Result<Self> {
        let filename = format!("clipboard.{}", image.format.extension());
        Self::check_size(&filename, image.bytes.len() as u64, max_file_size)?;
        let thumbnail = image::ImageReader::new(Cursor::new(&image.bytes))
            .with_guessed_format()
            .ok()
            .and_then(Self::image_thumbnail);
        Ok(Self {
            id,
            upload: AttachmentUpload::from_bytes(filename, image.format.mime_type(), image.bytes),
            thumbnail,
            error: None,
        })
    }

    fn check_size(filename: &str, size: u64, max_file_size: u64) -> anyhow::Result<()> {
        if size > max_file_size {
            let limit = if max_file_size.is_multiple_of(BYTES_PER_MB) {
                format!("{} Mb", max_file_size / BYTES_PER_MB)
            } else {
                format!("{max_file_size} bytes")
            };
            anyhow::bail!("{filename} exceeds the {limit} per-file limit.");
        }
        Ok(())
    }

    fn image_thumbnail(
        reader: image::ImageReader<impl BufRead + Seek>,
    ) -> Option<Arc<RenderImage>> {
        let mut pixels = reader
            .decode()
            .ok()?
            .thumbnail(THUMBNAIL_SIZE, THUMBNAIL_SIZE)
            .into_rgba8();
        // GPUI render images use BGRA.
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
    }

    fn preview(&self) -> AnyElement {
        if let Some(thumbnail) = &self.thumbnail {
            return img(thumbnail.clone())
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element();
        }
        let extension = Path::new(&self.upload.filename).extension();
        let label = match extension.filter(|extension| !extension.is_empty()) {
            Some(extension) => format!(".{}", extension.to_string_lossy()),
            None => "File".into(),
        };
        h_flex()
            .size_full()
            .justify_center()
            .px_2()
            .child(div().truncate().child(label))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Image, ImageFormat};

    use super::{
        AttachmentLimits, AttachmentPicker, AttachmentSelection, Composer, Context,
        DraftAttachment, Path, Window,
    };

    impl Composer {
        pub(in crate::components::chat) fn submit_for_test(
            &mut self,
            text: &str,
            path: Option<&Path>,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> anyhow::Result<()> {
            if let Some(path) = path {
                self.attachments.push(DraftAttachment::load(
                    self.next_attachment_id,
                    path,
                    self.limits.max_file_size,
                )?);
                self.next_attachment_id += 1;
            }
            self.input.update(cx, |input, cx| {
                input.set_value(text.to_owned(), window, cx);
            });
            self.submit(window, cx);
            Ok(())
        }
    }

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
    fn rejects_an_attachment_over_the_per_file_limit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("video.mp4");
        let file = std::fs::File::create(&path).unwrap();
        let limit = 8 * 1024 * 1024;
        file.set_len(limit + 1).unwrap();

        let error = DraftAttachment::load(0, &path, limit).err().unwrap();
        assert_eq!(
            error.to_string(),
            "video.mp4 exceeds the 8 Mb per-file limit."
        );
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
        let too_many = AttachmentSelection::ClipboardFiles(paths.clone());
        assert!(futures::executor::block_on(too_many.read(1, paths.len())).is_err());
        let selection = AttachmentSelection::ClipboardFiles(paths);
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
