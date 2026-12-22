use std::fmt::Display;
use std::sync::Arc;

use reqwest::Url;

pub(crate) type Path<'a> = &'a [&'a (dyn Display + Sync)];

macro_rules! path {
    [$($segment:expr),* $(,)?] => {
        &[$(&$segment),*]
    };
}

#[derive(Clone)]
pub(crate) struct BaseUrl(Arc<Url>);

impl BaseUrl {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let mut url = Url::parse(raw).ok()?;
        url.path_segments_mut().ok()?.pop_if_empty();
        Some(Self(Arc::new(url)))
    }

    pub(crate) fn child(&self, path: Path<'_>) -> Self {
        Self(Arc::new(self.join(path)))
    }

    pub(crate) fn join(&self, path: Path<'_>) -> Url {
        let mut url = Url::clone(&self.0);
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.extend(path.iter().map(ToString::to_string));
        }
        url
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(base: &str, path: Path<'_>) -> String {
        BaseUrl::parse(base).expect("a base").join(path).into()
    }

    #[test]
    fn a_base_keeps_its_own_path_with_or_without_a_slash() {
        for base in ["https://a.test/api", "https://a.test/api/"] {
            assert_eq!(
                joined(base, path!["channels", 5]),
                "https://a.test/api/channels/5"
            );
        }
        assert_eq!(
            joined("https://a.test", path!["icons"]),
            "https://a.test/icons"
        );
        assert_eq!(
            joined("wss://a.test/gateway/", path![]),
            "wss://a.test/gateway"
        );
    }

    #[test]
    fn a_segment_cannot_change_the_path_or_add_a_query() {
        assert_eq!(
            joined("https://a.test", path!["emojis", "a/../b?c#d%2F👍", "@me"]),
            "https://a.test/emojis/a%2F..%2Fb%3Fc%23d%252F%F0%9F%91%8D/@me"
        );
    }

    #[test]
    fn only_an_absolute_address_is_a_base() {
        for raw in ["", "/media", "a.test/api", "mailto:a@a.test"] {
            assert!(BaseUrl::parse(raw).is_none(), "{raw}");
        }
    }
}
