//! A file sent with a message.

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Attachment {
    pub filename: String,
    pub size: u64,
    #[serde(default)]
    pub content_type: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub proxy_url: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_a_full_attachment() {
        let attachment: Attachment = serde_json::from_value(json!({
            "id": "9", "filename": "cat.png", "size": 48_213,
            "content_type": "image/png",
            "url": "https://cdn.test/attachments/5/9/cat.png",
            "proxy_url": "https://media.test/attachments/5/9/cat.png?sig=x",
            "width": 1024, "height": null,
            "placeholder": "abc", "flags": 0, "nsfw": false, "duration": null,
        }))
        .expect("attachment");
        assert_eq!(attachment.size, 48_213);
        assert_eq!(attachment.content_type.as_deref(), Some("image/png"));
        assert_eq!(
            attachment.proxy_url.as_deref(),
            Some("https://media.test/attachments/5/9/cat.png?sig=x")
        );
        assert_eq!((attachment.width, attachment.height), (Some(1024), None));
    }
}
