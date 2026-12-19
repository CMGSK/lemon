//! What a server calls itself: the product name and image its admins set
//! under branding, so the sign-in form shows the server the way its own
//! sign-in page does.

use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identity {
    pub name: Option<String>,
    /// An absolute URL.
    pub icon: Option<String>,
}

/// The `app_public.branding` block of the discovery document.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Branding {
    product_name: Option<String>,
    icon_url: Option<String>,
    symbol_url: Option<String>,
    logo_url: Option<String>,
    favicon_url: Option<String>,
}

impl From<Branding> for Identity {
    /// Prefers the square images: the app icon, then the symbol, then the
    /// sign-in logo, then the favicon.
    fn from(branding: Branding) -> Self {
        let filled = |value: Option<String>| {
            value
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let icon = [
            branding.icon_url,
            branding.symbol_url,
            branding.logo_url,
            branding.favicon_url,
        ]
        .into_iter()
        .find_map(filled);
        Self {
            name: filled(branding.product_name),
            icon,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Branding, Identity};

    fn read(json: &str) -> Identity {
        serde_json::from_str::<Branding>(json).unwrap().into()
    }

    #[test]
    fn takes_the_product_name_and_the_first_image_set() {
        let found = read(
            r#"{"product_name":"calvos","icon_url":null,"symbol_url":"",
                "logo_url":"https://chat.lyly.moe/media/branding/0/4164bc31.webp",
                "favicon_url":"https://chat.lyly.moe/favicon.ico"}"#,
        );
        assert_eq!(found.name.as_deref(), Some("calvos"));
        assert_eq!(
            found.icon.as_deref(),
            Some("https://chat.lyly.moe/media/branding/0/4164bc31.webp")
        );
    }

    #[test]
    fn an_unbranded_server_has_neither() {
        assert_eq!(read("{}"), Identity::default());
    }

    #[test]
    fn reads_branding_from_the_discovery_document() {
        let document: crate::api::models::WellKnown = serde_json::from_str(
            r#"{"api_code_version":1,
                "endpoints":{"api":"a","media":"m","gateway":"g"},
                "app_public":{"branding":{"product_name":"calvos",
                    "logo_url":"https://chat.lyly.moe/media/branding/0/4164bc31.webp"}}}"#,
        )
        .unwrap();
        let found = Identity::from(document.app_public.branding);
        assert_eq!(found.name.as_deref(), Some("calvos"));
        assert!(found.icon.is_some());
    }
}
