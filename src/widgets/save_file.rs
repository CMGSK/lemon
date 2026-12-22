use std::path::PathBuf;

use anyhow::Result;
use gpui_kit::{AsyncWindowContext, PromptLevel};

use crate::runtime::RUNTIME;

pub(crate) async fn save_file(
    name: &str,
    bytes: Vec<u8>,
    cx: &mut AsyncWindowContext,
) -> Result<()> {
    let directory = dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("/"));
    let selection = cx.update(|_, cx| cx.prompt_for_new_path(&directory, Some(name)))?;
    if let Some(path) = selection.await?? {
        RUNTIME
            .spawn(async move { tokio::fs::write(path, bytes).await })
            .await??;
    }
    Ok(())
}

pub(crate) async fn show_error(cx: &mut AsyncWindowContext, title: &str, error: &anyhow::Error) {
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
