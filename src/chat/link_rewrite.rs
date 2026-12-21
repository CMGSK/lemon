use serde::{Deserialize, Serialize};

use lemon_components::markup::link;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Site {
    Twitter,
    TikTok,
}

impl Site {
    pub(crate) const ALL: [Self; 2] = [Self::Twitter, Self::TikTok];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Twitter => "Twitter / X",
            Self::TikTok => "TikTok",
        }
    }

    fn domains(self) -> &'static [&'static str] {
        match self {
            Self::Twitter => &["x.com", "twitter.com"],
            Self::TikTok => &["tiktok.com"],
        }
    }

    pub(crate) fn presets(self) -> &'static [&'static str] {
        match self {
            Self::Twitter => &["fxtwitter.com", "fixupx.com", "vxtwitter.com", "fixvx.com"],
            Self::TikTok => &["tnktok.com"],
        }
    }

    fn subdomain(self, host: &str) -> Option<&str> {
        self.domains().iter().find_map(|domain| {
            let subdomain = host.strip_suffix(domain)?;
            match subdomain {
                "" | "www." | "m." | "mobile." => Some(""),
                subdomain if subdomain.ends_with('.') => Some(subdomain),
                _ => None,
            }
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", content = "host", rename_all = "snake_case")]
pub(crate) enum Replacement {
    #[default]
    Off,
    Preset(String),
    Random,
    Custom(String),
}

impl Replacement {
    fn host(&self, site: Site) -> Option<&str> {
        let host = match self {
            Self::Off => return None,
            Self::Random => return fastrand::choice(site.presets()).copied(),
            Self::Preset(host) | Self::Custom(host) => host.trim(),
        };
        let host = ["https://", "http://"]
            .iter()
            .find_map(|scheme| host.strip_prefix(scheme))
            .unwrap_or(host)
            .trim_end_matches('/');
        let valid = !host.is_empty() && !host.contains(|c: char| c == '/' || c.is_whitespace());
        valid.then_some(host)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct LinkSettings {
    pub(crate) twitter: Replacement,
    pub(crate) tiktok: Replacement,
}

impl LinkSettings {
    pub(crate) fn get(&self, site: Site) -> &Replacement {
        match site {
            Site::Twitter => &self.twitter,
            Site::TikTok => &self.tiktok,
        }
    }

    pub(crate) fn get_mut(&mut self, site: Site) -> &mut Replacement {
        match site {
            Site::Twitter => &mut self.twitter,
            Site::TikTok => &mut self.tiktok,
        }
    }
}

pub(crate) fn rewrite(text: &str, links: &LinkSettings) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    let mut previous: Option<char> = None;
    while let Some(c) = text[index..].chars().next() {
        let rest = &text[index..];
        let consumed = match c {
            '`' => code(rest).inspect(|&len| out.push_str(&rest[..len])),
            'h' if !previous.is_some_and(char::is_alphanumeric) => link::bare(rest, previous)
                .inspect(|&len| {
                    let url = &rest[..len];
                    out.push_str(&swap(url, links).unwrap_or_else(|| url.to_owned()));
                }),
            _ => None,
        }
        .unwrap_or_else(|| {
            out.push(c);
            c.len_utf8()
        });
        previous = text[..index + consumed].chars().next_back();
        index += consumed;
    }
    out
}

fn code(rest: &str) -> Option<usize> {
    let ticks = rest.len() - rest.trim_start_matches('`').len();
    let fence = &rest[..ticks];
    let body = rest[ticks..].find(fence)?;
    Some(ticks + body + ticks)
}

fn swap(url: &str, links: &LinkSettings) -> Option<String> {
    let scheme = url.find("://")? + 3;
    let rest = &url[scheme..];
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..host_end].to_ascii_lowercase();
    let (site, subdomain) = Site::ALL
        .into_iter()
        .find_map(|site| Some((site, site.subdomain(&host)?)))?;
    let target = links.get(site).host(site)?;
    Some(format!(
        "{}{subdomain}{target}{}",
        &url[..scheme],
        &rest[host_end..]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed() -> LinkSettings {
        LinkSettings {
            twitter: Replacement::Preset("fxtwitter.com".into()),
            tiktok: Replacement::Custom(" https://tnktok.com/ ".into()),
        }
    }

    #[test]
    fn swaps_each_site_for_its_host() {
        assert_eq!(
            rewrite(
                "look https://x.com/a/status/1 and https://www.tiktok.com/@b/video/2?lang=en",
                &fixed()
            ),
            "look https://fxtwitter.com/a/status/1 and https://tnktok.com/@b/video/2?lang=en"
        );
        assert_eq!(
            rewrite("https://mobile.twitter.com/a/status/1", &fixed()),
            "https://fxtwitter.com/a/status/1"
        );
    }

    #[test]
    fn random_sends_each_link_through_a_preset() {
        let random = LinkSettings {
            twitter: Replacement::Random,
            ..LinkSettings::default()
        };
        let text = "https://x.com/a/status/1 ".repeat(20);
        for url in rewrite(&text, &random).split_whitespace() {
            let host = url
                .strip_prefix("https://")
                .and_then(|rest| rest.split('/').next());
            let host = host.expect("a host");
            assert!(Site::Twitter.presets().contains(&host), "{url}");
            assert!(url.ends_with("/a/status/1"), "{url}");
        }
    }

    #[test]
    fn keeps_short_link_subdomains() {
        assert_eq!(
            rewrite("https://vm.tiktok.com/ZM123/", &fixed()),
            "https://vm.tnktok.com/ZM123/"
        );
    }

    #[test]
    fn leaves_other_hosts_and_off_sites_alone() {
        let text = "https://fixupx.com/a https://notx.com/a https://example.com/x.com";
        assert_eq!(rewrite(text, &fixed()), text);
        let off = LinkSettings::default();
        assert_eq!(rewrite("https://x.com/a", &off), "https://x.com/a");
        let blank = LinkSettings {
            twitter: Replacement::Custom("  ".into()),
            ..LinkSettings::default()
        };
        assert_eq!(rewrite("https://x.com/a", &blank), "https://x.com/a");
    }

    #[test]
    fn leaves_code_as_written() {
        let text = "`https://x.com/a` ```\nhttps://x.com/b\n``` https://x.com/c";
        assert_eq!(
            rewrite(text, &fixed()),
            "`https://x.com/a` ```\nhttps://x.com/b\n``` https://fxtwitter.com/c"
        );
        assert_eq!(
            rewrite("a ` https://x.com/a", &fixed()),
            "a ` https://fxtwitter.com/a"
        );
    }

    #[test]
    fn swaps_masked_and_bracketed_links() {
        assert_eq!(
            rewrite("[post](https://x.com/a) <https://x.com/b>", &fixed()),
            "[post](https://fxtwitter.com/a) <https://fxtwitter.com/b>"
        );
    }
}
