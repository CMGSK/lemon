use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context as _, bail};
use serde::Deserialize;

use lemon_theme::theme_import::extract_themes_from_vsix;
use lemon_theme::tokens::CustomTheme;

const SEARCH_URL: &str = "https://open-vsx.org/api/-/search";
const MAX_VSIX_DOWNLOAD: u64 = 24 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct OpenVsxExtension {
    pub id: String,
    pub namespace: String,
    pub display_name: String,
    pub description: String,
    pub download_count: u64,
    pub download_url: String,
    pub icon_url: Option<String>,
}

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    extensions: Vec<RawExtension>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawExtension {
    namespace: String,
    name: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    download_count: u64,
    #[serde(default)]
    deprecated: bool,
    #[serde(default)]
    files: RawFiles,
}

#[derive(Default, Deserialize)]
struct RawFiles {
    #[serde(default)]
    download: Option<String>,
    #[serde(default)]
    icon: Option<String>,
}

fn http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent("Lemon-Chat/0.1")
            .timeout(Duration::from_secs(18))
            .build()
            .unwrap_or_default()
    })
}

pub async fn search_open_vsx(query: &str) -> anyhow::Result<Vec<OpenVsxExtension>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let response = http_client()
        .get(SEARCH_URL)
        .query(&[
            ("query", trimmed),
            ("category", "Themes"),
            ("size", "16"),
            ("sortBy", "relevance"),
            ("sortOrder", "desc"),
        ])
        .send()
        .await
        .context("Couldn't reach Open VSX")?;
    if !response.status().is_success() {
        bail!("Open VSX returned HTTP {}", response.status());
    }
    let parsed: SearchResponse = response
        .json()
        .await
        .context("Couldn't read Open VSX search response")?;

    let mut items: Vec<OpenVsxExtension> = parsed
        .extensions
        .into_iter()
        .filter(|ext| !ext.deprecated)
        .filter_map(|ext| {
            let download_url = ext.files.download?;
            let display_name = ext
                .display_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| ext.name.clone());
            Some(OpenVsxExtension {
                id: format!("{}.{}", ext.namespace, ext.name),
                namespace: ext.namespace,
                display_name,
                description: ext.description.unwrap_or_default(),
                download_count: ext.download_count,
                download_url,
                icon_url: ext.files.icon,
            })
        })
        .collect();

    // Push obvious icon-only packs below color themes so users see color themes first.
    items.sort_by_key(|ext| looks_like_icon_pack(&ext.display_name, &ext.description));
    items.truncate(10);
    Ok(items)
}

fn looks_like_icon_pack(name: &str, description: &str) -> bool {
    let hay = format!(
        "{} {}",
        name.to_ascii_lowercase(),
        description.to_ascii_lowercase()
    );
    (hay.contains("icon theme") || hay.contains("file icons") || hay.contains("product icon"))
        && !hay.contains("color theme")
}

pub async fn fetch_vsix_themes(
    download_url: &str,
    source_id: &str,
) -> anyhow::Result<Vec<CustomTheme>> {
    let response = http_client()
        .get(download_url)
        .send()
        .await
        .context("Couldn't download theme package from Open VSX")?;
    if !response.status().is_success() {
        bail!("Open VSX download returned HTTP {}", response.status());
    }
    if response
        .content_length()
        .is_some_and(|len| len > MAX_VSIX_DOWNLOAD)
    {
        bail!("Theme package is larger than 24 MB.");
    }
    let bytes = response
        .bytes()
        .await
        .context("Couldn't read theme package")?;
    if bytes.len() as u64 > MAX_VSIX_DOWNLOAD {
        bail!("Theme package is larger than 24 MB.");
    }
    let themes = extract_themes_from_vsix(&bytes, source_id)?;
    if themes.is_empty() {
        bail!("This extension has no color themes (it may be an icon pack).");
    }
    Ok(themes)
}
