use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identity {
    pub name: Option<String>,
    pub icon: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Branding {
    product_name: Option<String>,
    icon_url: Option<String>,
    symbol_url: Option<String>,
    logo_url: Option<String>,
    favicon_url: Option<String>,
}

impl From<Branding> for Identity {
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
        let document: crate::WellKnown = serde_json::from_str(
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
