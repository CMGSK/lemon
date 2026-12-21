//! Link previews Fluxer's server attaches to messages, as `MessageEmbedResponse`.

use serde::{Deserialize, Deserializer};

/// `EmbedMediaFlags.IS_ANIMATED`.
const IS_ANIMATED: u32 = 1 << 5;

#[derive(Debug, Clone, Deserialize)]
pub struct Embed {
    #[serde(rename = "type")]
    pub kind: EmbedKind,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub timestamp: Option<jiff::Timestamp>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub author: Option<EmbedAuthor>,
    #[serde(default)]
    pub provider: Option<EmbedAuthor>,
    #[serde(default)]
    pub thumbnail: Option<EmbedMedia>,
    #[serde(default)]
    pub image: Option<EmbedMedia>,
    #[serde(default)]
    pub video: Option<EmbedMedia>,
    #[serde(default)]
    pub footer: Option<EmbedFooter>,
    #[serde(default, deserialize_with = "or_default")]
    pub fields: Vec<EmbedField>,
}

/// The kinds this client draws differently; the rest are `Other`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "String")]
pub enum EmbedKind {
    Rich,
    Gifv,
    Other(String),
}

/// Also the shape of an embed's provider, whose `name` may be missing.
#[derive(Debug, Clone, Deserialize)]
pub struct EmbedAuthor {
    #[serde(default, deserialize_with = "or_default")]
    pub name: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub proxy_icon_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EmbedMedia {
    pub url: String,
    #[serde(default)]
    pub proxy_url: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub flags: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EmbedFooter {
    #[serde(default, deserialize_with = "or_default")]
    pub text: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub proxy_icon_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EmbedField {
    pub name: String,
    pub value: String,
    #[serde(default, deserialize_with = "or_default")]
    pub inline: bool,
}

impl From<String> for EmbedKind {
    fn from(kind: String) -> Self {
        match kind.as_str() {
            "rich" => Self::Rich,
            "gifv" => Self::Gifv,
            _ => Self::Other(kind),
        }
    }
}

impl EmbedMedia {
    pub fn is_animated(&self) -> bool {
        self.flags & IS_ANIMATED != 0 || self.content_type.as_deref() == Some("image/gif")
    }
}

/// Fluxer sends `null` for empty optional fields.
pub(crate) fn or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}

/// Drops the embeds this client cannot read, so one odd preview never hides
/// its message.
pub(crate) fn lenient_embeds<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Embed>, D::Error> {
    let values: Option<Vec<serde_json::Value>> = Option::deserialize(deserializer)?;
    Ok(values
        .into_iter()
        .flatten()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_nulls_as_empty_and_unknown_kinds_as_other() {
        let embed: Embed = serde_json::from_value(json!({
            "type": "bluesky", "url": null, "fields": null, "children": null, "nsfw": null,
            "provider": {"name": null, "url": "https://bsky.app"},
            "image": {"url": "https://x.test/a.gif", "flags": null, "content_type": "image/gif"},
        }))
        .expect("embed");

        assert_eq!(embed.kind, EmbedKind::Other("bluesky".into()));
        assert!(embed.fields.is_empty());
        assert_eq!(
            embed.provider.map(|provider| provider.name),
            Some(String::new())
        );
        assert!(embed.image.is_some_and(|image| image.is_animated()));
    }

    #[test]
    fn skips_embeds_it_cannot_read() {
        #[derive(Deserialize)]
        struct Holder {
            #[serde(deserialize_with = "lenient_embeds")]
            embeds: Vec<Embed>,
        }
        let holder: Holder = serde_json::from_value(json!({"embeds": [
            {"type": "rich", "url": 5},
            {"type": "link", "title": "kept"},
        ]}))
        .expect("holder");

        assert_eq!(holder.embeds.len(), 1);
        assert_eq!(holder.embeds[0].title.as_deref(), Some("kept"));
    }
}
