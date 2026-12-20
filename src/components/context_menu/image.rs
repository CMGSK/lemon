use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context as _, Result, ensure};
use futures::io::AsyncReadExt as _;
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _};
use gpui_kit::http_client::{AsyncBody, HttpClient};
use gpui_kit::*;

use super::message::{MessageActions, message_items};
use super::style::{card, row};
use crate::components::chat::clipboard::write_image;
use crate::runtime::RUNTIME;

pub(in crate::components) fn image_menu(
    element: Stateful<Div>,
    actions: MessageActions,
    name: SharedString,
    original: SharedString,
    preview: SharedString,
) -> ContextMenu<Stateful<Div>> {
    element.context_menu(move |menu, _, _| {
        let missing = original.is_empty();
        let copy = {
            let (original, preview) = (original.clone(), preview.clone());
            row("Copy image", IconName::Image)
                .on_click(move |_, window, cx| {
                    copy_image(original.clone(), preview.clone(), window, cx);
                })
                .disabled(missing)
        };
        let download = {
            let (original, name) = (original.clone(), name.clone());
            row("Download image", IconName::Download)
                .on_click(move |_, window, cx| {
                    download_image(original.clone(), name.clone(), window, cx);
                })
                .disabled(missing)
        };
        message_items(card(menu), &actions)
            .separator()
            .item(copy)
            .item(download)
    })
}

fn copy_image(original: SharedString, preview: SharedString, window: &Window, cx: &App) {
    let client = cx.http_client();
    let image = cx.background_executor().spawn(async move {
        match clipboard_image(client.clone(), &original).await {
            Err(_) if !preview.is_empty() && preview != original => {
                tracing::warn!("Could not copy original image; trying the preview");
                clipboard_image(client, &preview).await
            }
            result => result,
        }
    });
    window
        .spawn(cx, async move |cx| {
            let result = match image.await {
                Ok((format, bytes)) => cx
                    .update(|_, _| write_image(format, bytes))
                    .and_then(|result| result),
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                tracing::error!("Could not copy image to clipboard");
                show_error(cx, "Couldn't copy image", &error).await;
            }
        })
        .detach();
}

fn download_image(url: SharedString, name: SharedString, window: &Window, cx: &App) {
    let client = cx.http_client();
    let image = cx
        .background_executor()
        .spawn(async move { load(client, &url).await });
    window
        .spawn(cx, async move |cx| {
            let result = async {
                let (bytes, format) = image.await?;
                let name = save_name(&name, format);
                let directory = dirs::download_dir()
                    .or_else(dirs::home_dir)
                    .unwrap_or_else(|| PathBuf::from("/"));
                let selection =
                    cx.update(|_, cx| cx.prompt_for_new_path(&directory, Some(&name)))?;
                if let Some(path) = selection.await?? {
                    RUNTIME
                        .spawn(async move { tokio::fs::write(path, bytes).await })
                        .await??;
                }
                anyhow::Ok(())
            }
            .await;
            if let Err(error) = result {
                tracing::error!("Could not download image");
                show_error(cx, "Couldn't download image", &error).await;
            }
        })
        .detach();
}

async fn clipboard_image(client: Arc<dyn HttpClient>, url: &str) -> Result<(ImageFormat, Vec<u8>)> {
    let (bytes, format) = load(client, url).await?;
    let format = format.context("This image format isn't supported by the clipboard.")?;
    Ok((format, bytes))
}

async fn load(client: Arc<dyn HttpClient>, url: &str) -> Result<(Vec<u8>, Option<ImageFormat>)> {
    let mut response = client.get(url, AsyncBody::empty(), true).await?;
    ensure!(
        response.status().is_success(),
        "The server returned {}.",
        response.status()
    );
    let mime = response
        .headers()
        .get("content-type")
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.split(';').next())
        .map(str::trim)
        .filter(|mime| mime.starts_with("image/"))
        .map(str::to_owned);
    let mut bytes = Vec::new();
    response.body_mut().read_to_end(&mut bytes).await?;
    let mime = image::guess_format(&bytes)
        .ok()
        .map(|format| format.to_mime_type())
        .or(mime.as_deref())
        // The image cache can return an SVG without its original HTTP headers.
        .or_else(|| {
            resvg::usvg::Tree::from_data(&bytes, &resvg::usvg::Options::default())
                .is_ok()
                .then_some("image/svg+xml")
        });
    ensure!(
        !bytes.is_empty() && mime.is_some(),
        "The response wasn't an image."
    );
    let format = mime.and_then(ImageFormat::from_mime_type);
    Ok((bytes, format))
}

fn save_name(name: &str, format: Option<ImageFormat>) -> String {
    let name = Path::new(name)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.contains('\0'))
        .unwrap_or("image");
    match (Path::new(name).extension(), format) {
        (None, Some(format)) => format!("{name}.{}", format.extension()),
        _ => name.to_owned(),
    }
}

async fn show_error(cx: &mut AsyncWindowContext, title: &str, error: &anyhow::Error) {
    if let Ok(answer) = cx.update(|window, cx| {
        window.prompt(
            PromptLevel::Warning,
            title,
            Some(&error.to_string()),
            &["OK"],
            cx,
        )
    }) {
        let _ = answer.await;
    }
}
