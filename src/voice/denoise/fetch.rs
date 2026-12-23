//! The DPDFNet model file, downloaded once into the cache.

use std::path::PathBuf;

use anyhow::Context as _;
use sha2::{Digest, Sha256};

const NAME: &str = "dpdfnet2_48khz_hr.onnx";
const URL: &str = "https://huggingface.co/Ceva-IP/DPDFNet/resolve/main/onnx/dpdfnet2_48khz_hr.onnx";
const SHA256: &str = "7f0575a5cec0ba4ffd8f8bd657e06d007e4ccdd955d76faab922b9d3291dc14b";

/// The model's path, downloading it first if it is missing or damaged.
pub async fn model() -> anyhow::Result<PathBuf> {
    let dir = dirs::cache_dir()
        .context("no cache directory")?
        .join("lemon")
        .join("models");
    let path = dir.join(NAME);
    let check_path = path.clone();
    let cached_valid = tokio::task::spawn_blocking(move || {
        std::fs::read(&check_path).is_ok_and(|bytes| matches(&bytes))
    })
    .await
    .unwrap_or(false);
    if cached_valid {
        return Ok(path);
    }
    tracing::info!("voice: downloading {URL}");
    let bytes = reqwest::get(URL).await?.error_for_status()?.bytes().await?;
    let verify = bytes.clone();
    let ok = tokio::task::spawn_blocking(move || matches(&verify))
        .await
        .unwrap_or(false);
    anyhow::ensure!(ok, "{URL} is not the expected model");
    tokio::fs::create_dir_all(&dir).await?;
    let partial = dir.join(format!("{NAME}.part"));
    tokio::fs::write(&partial, &bytes).await?;
    tokio::fs::rename(&partial, &path).await?;
    Ok(path)
}

fn matches(bytes: &[u8]) -> bool {
    format!("{:x}", Sha256::digest(bytes)) == SHA256
}
