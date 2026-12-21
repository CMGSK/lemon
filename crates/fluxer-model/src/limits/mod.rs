//! Fluxer's instance limit rules from discovery, and which of them apply to
//! an account in a guild.

mod account;
mod attachment;
mod share;
mod voice_bitrate;

use std::collections::HashMap;

use serde::Deserialize;

pub use account::{AccountLimits, CallLimits, EmojiLimits};
pub use attachment::AttachmentLimits;
pub use share::ShareLimits;

#[derive(Debug, Default, Deserialize)]
pub struct LimitConfig {
    rules: Vec<Rule>,
}

/// Rules this client cannot read fall back to the defaults, so a newer
/// instance format never blocks sign-in.
pub fn lenient<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<LimitConfig>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).ok())
}

#[derive(Debug, Deserialize)]
struct Rule {
    filters: Option<Filters>,
    #[serde(flatten)]
    values: Values,
}

#[derive(Debug, Deserialize)]
struct Filters {
    #[serde(default)]
    traits: Vec<String>,
    #[serde(default, rename = "guildFeatures")]
    guild_features: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Values {
    /// Discovery v2 omits values equal to the defaults.
    Delta { overrides: HashMap<String, f64> },
    /// Older snapshots apply only the keys present on the rule.
    Snapshot { limits: HashMap<String, f64> },
}

/// The rules that apply to one account in one guild, least specific first.
pub struct MatchedRules<'a>(Vec<(usize, &'a Values)>);

impl LimitConfig {
    pub fn matching(&self, traits: &[String], guild_features: &[String]) -> MatchedRules<'_> {
        let mut matched = Vec::new();
        for rule in &self.rules {
            let mut specificity = 0;
            if let Some(filters) = &rule.filters {
                if !filters
                    .traits
                    .iter()
                    .all(|t| traits.iter().any(|own| own.eq_ignore_ascii_case(t)))
                    || !filters
                        .guild_features
                        .iter()
                        .all(|f| guild_features.contains(f))
                {
                    continue;
                }
                specificity = filters.traits.len() + filters.guild_features.len();
            }
            matched.push((specificity, &rule.values));
        }
        matched.sort_by_key(|(specificity, _)| *specificity);
        MatchedRules(matched)
    }
}

impl MatchedRules<'_> {
    /// A rule with no filters replaces the value; a matching filtered rule
    /// can only raise it. Negative values are ignored.
    pub fn value(&self, key: &str, default: i64) -> i64 {
        let mut value = default;
        for &(specificity, values) in &self.0 {
            let next = match values {
                Values::Delta { overrides } => overrides.get(key).map_or(default, |&n| n as i64),
                Values::Snapshot { limits } => match limits.get(key) {
                    Some(&n) => n as i64,
                    None => continue,
                },
            };
            if next < 0 {
                continue;
            }
            value = if specificity == 0 {
                next
            } else {
                value.max(next)
            };
        }
        value
    }
}
