use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use anyhow::Context as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    InputEvent, InputGroup, InputGroupAddon, InputGroupAddonAlignment, InputGroupButton, Textarea,
    TextareaState,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::ImageUpload;

pub struct Composer {
    input: Entity<TextareaState>,
    images: Vec<DraftImage>,
    picker: Option<Task<()>>,
    image_error: Option<SharedString>,
    _enter: Subscription,
}

struct DraftImage {
    upload: ImageUpload,
    thumbnail: Arc<RenderImage>,
}

#[derive(Clone)]
pub struct Submit {
    pub text: SharedString,
    pub images: Vec<ImageUpload>,
}

impl EventEmitter<Submit> for Composer {}

const MAX_ROWS: usize = 10;
const THUMBNAIL_SIZE: u32 = 144;

impl Composer {
    pub fn new(
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, MAX_ROWS)
                .submit_on_enter(true)
                .placeholder(placeholder)
        });
        let enter = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = event {
                this.submit(window, cx);
            }
        });
        cx.on_release(|this, cx| {
            for image in this.images.drain(..) {
                cx.drop_image(image.thumbnail, None);
            }
        })
        .detach();
        Self {
            input,
            images: Vec::new(),
            picker: None,
            image_error: None,
            _enter: enter,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.input.read(cx).value();
        let text = value.trim();
        if self.picker.is_some() || (text.is_empty() && self.images.is_empty()) {
            return;
        }
        let images = self
            .images
            .drain(..)
            .map(|image| {
                cx.drop_image(image.thumbnail, Some(window));
                image.upload
            })
            .collect();
        cx.emit(Submit {
            text: text.to_owned().into(),
            images,
        });
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.image_error = None;
        cx.notify();
    }

    fn pick_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some() {
            return;
        }
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach images".into()),
        });
        let executor = cx.background_executor().clone();
        self.image_error = None;
        self.picker = Some(cx.spawn_in(window, async move |view, cx| {
            let result = async {
                let Some(paths) = selection.await?? else {
                    return Ok(Vec::new());
                };
                executor
                    .spawn(async move { paths.iter().map(|path| DraftImage::load(path)).collect() })
                    .await
            }
            .await;
            view.update_in(cx, |this, window, cx| {
                this.picker = None;
                match result {
                    Ok(images) => this.images.extend(images),
                    Err(error) => this.image_error = Some(format!("{error:#}").into()),
                }
                this.focus(window, cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn remove_image(&mut self, id: ImageId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .images
            .iter()
            .position(|image| image.thumbnail.id == id)
        {
            cx.drop_image(self.images.remove(index).thumbnail, Some(window));
            self.focus(window, cx);
            cx.notify();
        }
    }

    fn render_images(&self, cx: &mut Context<Self>) -> InputGroupAddon {
        InputGroupAddon::new("composer-images")
            .align(InputGroupAddonAlignment::BlockStart)
            .child(
                h_flex()
                    .id("composer-thumbnails")
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .overflow_x_scroll()
                    .children(self.images.iter().map(|image| {
                        let id = image.thumbnail.id;
                        let label = format!("Remove {}", image.upload.filename);
                        div()
                            .id(("draft-image", id.0))
                            .relative()
                            .flex_none()
                            .size(px(72.))
                            .overflow_hidden()
                            .rounded_md()
                            .bg(cx.theme().muted)
                            .child(
                                img(image.thumbnail.clone())
                                    .size_full()
                                    .object_fit(ObjectFit::Contain),
                            )
                            .child(
                                div().absolute().top_1().right_1().child(
                                    Button::new("remove-image")
                                        .secondary()
                                        .xsmall()
                                        .icon(IconName::Close)
                                        .accessibility_label(label.clone())
                                        .tooltip(label)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.remove_image(id, window, cx);
                                        })),
                                ),
                            )
                    })),
            )
    }
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = InputGroup::new("composer-input")
            .input(Textarea::new(&self.input).min_h_0())
            .addon(
                InputGroupAddon::new("composer-actions")
                    .align(InputGroupAddonAlignment::InlineEnd)
                    .child(
                        InputGroupButton::new("attach-images")
                            .icon(gpui_kit::assets::IconName::Image)
                            .accessibility_label("Attach images")
                            .tooltip("Attach images")
                            .disabled(self.picker.is_some())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.pick_images(window, cx)),
                            ),
                    ),
            )
            .when(!self.images.is_empty(), |input| {
                input.addon(self.render_images(cx))
            });
        v_flex()
            .w_full()
            .px_4()
            .pb_4()
            .gap_1()
            .child(input)
            .when_some(self.image_error.clone(), |this, error| {
                this.child(div().text_xs().text_color(cx.theme().danger).child(error))
            })
    }
}

impl DraftImage {
    fn load(path: &Path) -> anyhow::Result<Self> {
        let filename = path
            .file_name()
            .context("The selected image has no filename")?
            .to_string_lossy()
            .into_owned();
        let bytes = std::fs::read(path).with_context(|| format!("Couldn't read {filename}"))?;
        let reader = image::ImageReader::new(Cursor::new(&bytes)).with_guessed_format()?;
        let format = reader
            .format()
            .with_context(|| format!("{filename} is not a supported image"))?;
        let mut pixels = reader
            .decode()
            .with_context(|| format!("Couldn't open {filename} as an image"))?
            .thumbnail(THUMBNAIL_SIZE, THUMBNAIL_SIZE)
            .into_rgba8();
        // GPUI render images use BGRA.
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Ok(Self {
            upload: ImageUpload {
                filename,
                content_type: format.to_mime_type(),
                bytes: bytes.into(),
            },
            thumbnail: Arc::new(RenderImage::new([image::Frame::new(pixels)])),
        })
    }
}
