//! Minimal, bounded ZIP/VSIX reader for extracting VS Code color themes from
//! Open VSX `.vsix` archives without pulling in heavy archive crates.

use std::collections::HashMap;
use std::io::Read as _;

use anyhow::{Context as _, anyhow, bail};
use flate2::read::DeflateDecoder;
use serde::Deserialize;
use serde_json::Value;

use super::parse::{parse_theme_value, strip_jsonc};
use crate::design::tokens::CustomTheme;

const MAX_ARCHIVE_BYTES: usize = 32 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 10 * 1024 * 1024;
const MAX_ENTRIES: usize = 8192;
const MAX_INCLUDE_DEPTH: usize = 4;

#[derive(Debug, Deserialize)]
struct PackageManifest {
    #[serde(default)]
    contributes: Contributes,
}

#[derive(Debug, Default, Deserialize)]
struct Contributes {
    #[serde(default)]
    themes: Vec<ThemeContribution>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThemeContribution {
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    ui_theme: Option<String>,
    path: String,
}

#[derive(Clone, Copy)]
struct ZipEntry {
    method: u16,
    compressed_size: usize,
    uncompressed_size: usize,
    local_header_offset: usize,
}

pub(super) fn extract_themes_from_vsix(
    bytes: &[u8],
    source_id: &str,
) -> anyhow::Result<Vec<CustomTheme>> {
    let archive = ZipArchive::parse(bytes)?;

    let (base_dir, manifest_bytes) = if let Some(b) = archive.read("extension/package.json")? {
        ("extension", b)
    } else if let Some(b) = archive.read("package.json")? {
        ("", b)
    } else {
        bail!("VSIX archive is missing extension/package.json.");
    };

    let manifest_text =
        String::from_utf8(manifest_bytes).context("package.json is not valid UTF-8")?;
    let manifest: PackageManifest =
        serde_json::from_str(&strip_jsonc(&manifest_text)).context("Couldn't read package.json")?;

    let mut themes = Vec::new();
    for contrib in manifest.contributes.themes {
        let entry_path = resolve_path(base_dir, &contrib.path);
        let Ok(value) = load_theme_json_with_includes(&archive, &entry_path, 0) else {
            continue;
        };
        let fallback_name = contrib
            .label
            .as_deref()
            .or(contrib.id.as_deref())
            .or_else(|| entry_path.rsplit('/').next());
        if let Ok(mut theme) = parse_theme_value(
            &value,
            fallback_name,
            contrib.ui_theme.as_deref(),
            Some(source_id),
        ) {
            // Prefer the manifest's user-facing `label` when present (VS Code
            // theme JSONs often omit `name` or use an internal identifier).
            if let Some(label) = contrib
                .label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                theme.name = label.to_owned();
                theme.id = super::parse::make_id(Some(source_id), &theme.name);
            }
            themes.push(theme);
        }
    }

    Ok(themes)
}

fn load_theme_json_with_includes(
    archive: &ZipArchive<'_>,
    entry_path: &str,
    depth: usize,
) -> anyhow::Result<Value> {
    if depth > MAX_INCLUDE_DEPTH {
        bail!("Theme include chain is too deep.");
    }
    let bytes = archive
        .read(entry_path)?
        .ok_or_else(|| anyhow!("Missing theme file {entry_path}"))?;
    let text = String::from_utf8(bytes).context("Theme file is not valid UTF-8")?;
    let mut value: Value =
        serde_json::from_str(&strip_jsonc(&text)).context("Invalid theme JSON")?;

    if let Some(include_rel) = value
        .get("include")
        .and_then(Value::as_str)
        .map(str::to_owned)
    {
        let parent_dir = entry_path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let parent_path = resolve_path(parent_dir, &include_rel);
        if let Ok(base) = load_theme_json_with_includes(archive, &parent_path, depth + 1) {
            value = merge_theme_values(base, value);
        }
    }
    Ok(value)
}

fn merge_theme_values(base: Value, overlay: Value) -> Value {
    let (mut base_obj, overlay_obj) = match (base, overlay) {
        (Value::Object(base_obj), Value::Object(overlay_obj)) => (base_obj, overlay_obj),
        (_, overlay) => return overlay,
    };
    for (key, val) in overlay_obj {
        if key == "colors"
            && let (Some(base_colors), Value::Object(over_colors)) = (
                base_obj.get_mut("colors").and_then(Value::as_object_mut),
                &val,
            )
        {
            for (ck, cv) in over_colors {
                base_colors.insert(ck.clone(), cv.clone());
            }
            continue;
        }
        if key == "tokenColors"
            && let (Some(base_tokens), Value::Array(over_tokens)) = (
                base_obj
                    .get_mut("tokenColors")
                    .and_then(Value::as_array_mut),
                &val,
            )
        {
            base_tokens.extend(over_tokens.iter().cloned());
            continue;
        }
        base_obj.insert(key, val);
    }
    Value::Object(base_obj)
}

fn resolve_path(base_dir: &str, relative: &str) -> String {
    let mut parts: Vec<&str> = base_dir
        .split(['/', '\\'])
        .filter(|p| !p.is_empty())
        .collect();
    for segment in relative.split(['/', '\\']) {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            seg => parts.push(seg),
        }
    }
    parts.join("/")
}

struct ZipArchive<'a> {
    data: &'a [u8],
    entries: HashMap<String, ZipEntry>,
}

impl<'a> ZipArchive<'a> {
    fn parse(data: &'a [u8]) -> anyhow::Result<Self> {
        if data.len() > MAX_ARCHIVE_BYTES {
            bail!("VSIX archive is larger than 32 MB.");
        }
        if data.len() < 22 {
            bail!("Not a valid ZIP/VSIX archive.");
        }

        // Find End of Central Directory record (0x06054b50).
        let search_start = data.len().saturating_sub(65_535 + 22);
        let eocd_pos = (search_start..=data.len() - 22)
            .rev()
            .find(|&pos| u32_le(data, pos) == Some(0x0605_4b50))
            .ok_or_else(|| anyhow!("Not a valid ZIP/VSIX archive (missing EOCD)."))?;

        let entry_count = u16_le(data, eocd_pos + 10).unwrap_or(0) as usize;
        if entry_count > MAX_ENTRIES {
            bail!("VSIX archive has too many entries.");
        }
        let cd_size = u32_le(data, eocd_pos + 12).unwrap_or(0) as usize;
        let cd_offset = u32_le(data, eocd_pos + 16).unwrap_or(0) as usize;
        let cd_end = cd_offset
            .checked_add(cd_size)
            .filter(|&end| end <= data.len())
            .ok_or_else(|| anyhow!("Corrupt ZIP central directory."))?;

        let mut entries = HashMap::with_capacity(entry_count.min(256));
        let mut cursor = cd_offset;
        while cursor + 46 <= cd_end {
            if u32_le(data, cursor) != Some(0x0201_4b50) {
                break;
            }
            let method = u16_le(data, cursor + 10).unwrap_or(0);
            let compressed_size = u32_le(data, cursor + 20).unwrap_or(0) as usize;
            let uncompressed_size = u32_le(data, cursor + 24).unwrap_or(0) as usize;
            let name_len = u16_le(data, cursor + 28).unwrap_or(0) as usize;
            let extra_len = u16_le(data, cursor + 30).unwrap_or(0) as usize;
            let comment_len = u16_le(data, cursor + 32).unwrap_or(0) as usize;
            let local_header_offset = u32_le(data, cursor + 42).unwrap_or(0) as usize;

            let name_start = cursor + 46;
            let name_end = name_start + name_len;
            if name_end > cd_end {
                break;
            }
            let raw_name = String::from_utf8_lossy(&data[name_start..name_end]);
            let norm_name = raw_name.replace('\\', "/").to_ascii_lowercase();
            entries.insert(
                norm_name,
                ZipEntry {
                    method,
                    compressed_size,
                    uncompressed_size,
                    local_header_offset,
                },
            );
            cursor = name_end + extra_len + comment_len;
        }

        Ok(Self { data, entries })
    }

    fn read(&self, path: &str) -> anyhow::Result<Option<Vec<u8>>> {
        let key = path.replace('\\', "/").to_ascii_lowercase();
        let Some(&entry) = self.entries.get(&key) else {
            return Ok(None);
        };
        if entry.uncompressed_size > MAX_ENTRY_BYTES {
            bail!("Theme entry {path} exceeds 10 MB limit.");
        }
        let off = entry.local_header_offset;
        if off + 30 > self.data.len() || u32_le(self.data, off) != Some(0x0403_4b50) {
            bail!("Corrupt local file header for {path}.");
        }
        let name_len = u16_le(self.data, off + 26).unwrap_or(0) as usize;
        let extra_len = u16_le(self.data, off + 28).unwrap_or(0) as usize;
        let data_start = off + 30 + name_len + extra_len;
        let data_end = data_start
            .checked_add(entry.compressed_size)
            .filter(|&end| end <= self.data.len())
            .ok_or_else(|| anyhow!("Truncated entry {path}."))?;
        let slice = &self.data[data_start..data_end];

        match entry.method {
            0 => Ok(Some(slice.to_vec())),
            8 => {
                let mut decoder = DeflateDecoder::new(slice).take((MAX_ENTRY_BYTES + 1) as u64);
                let mut out = Vec::with_capacity(entry.uncompressed_size.min(MAX_ENTRY_BYTES));
                decoder
                    .read_to_end(&mut out)
                    .with_context(|| format!("Couldn't inflate {path}"))?;
                if out.len() > MAX_ENTRY_BYTES {
                    bail!("Theme entry {path} exceeds 10 MB limit.");
                }
                Ok(Some(out))
            }
            other => bail!("Unsupported ZIP compression method {other} for {path}."),
        }
    }
}

fn u16_le(data: &[u8], offset: usize) -> Option<u16> {
    let bytes: [u8; 2] = data.get(offset..offset + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn u32_le(data: &[u8], offset: usize) -> Option<u32> {
    let bytes: [u8; 4] = data.get(offset..offset + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use flate2::{Compression, write::DeflateEncoder};

    use super::*;
    use crate::design::tokens::Mode;

    fn build_test_zip(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for &(name, content, deflate) in files {
            let local_offset = out.len() as u32;
            let (method, payload): (u16, Vec<u8>) = if deflate {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
                enc.write_all(content).unwrap();
                (8, enc.finish().unwrap())
            } else {
                (0, content.to_vec())
            };
            // Local file header
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes()); // time/date
            out.extend_from_slice(&0u32.to_le_bytes()); // crc
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&(content.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&payload);

            // Central directory header
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            central.extend_from_slice(&(content.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&local_offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        // EOCD
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn extracts_deflated_vsix_with_include_inheritance() {
        let pkg = br#"{
            "contributes": {
                "themes": [
                    { "label": "Night Owl", "uiTheme": "vs-dark", "path": "./themes/night.json" }
                ]
            }
        }"#;
        let base = br##"{
            "colors": {
                "editor.background": "#011627",
                "editor.foreground": "#d6deeb",
                "button.background": "#7e57c2"
            }
        }"##;
        let child = br##"{
            "include": "./base.json",
            "colors": {
                "activityBar.background": "#01111d"
            }
        }"##;
        let vsix = build_test_zip(&[
            ("extension/package.json", pkg, true),
            ("extension/themes/base.json", base, false),
            ("extension/themes/night.json", child, true),
        ]);

        let themes = extract_themes_from_vsix(&vsix, "sdras.night-owl").expect("extract");
        assert_eq!(themes.len(), 1);
        assert_eq!(themes[0].name, "Night Owl");
        assert_eq!(themes[0].appearance, Mode::Dark);
        assert_eq!(themes[0].palette.sheet, 0x011627);
        assert_eq!(themes[0].palette.window, 0x01111d);
        assert_eq!(themes[0].palette.accent, 0x7e57c2);
    }
}
