//! How many files a message may carry, and how large each may be.
use super::limits::MatchedRules;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttachmentLimits {
    pub max_file_size: u64,
    pub max_count: usize,
}

impl Default for AttachmentLimits {
    /// Fluxer's release defaults, which discovery leaves out.
    fn default() -> Self {
        Self {
            max_file_size: 25 * 1024 * 1024,
            max_count: 10,
        }
    }
}

impl AttachmentLimits {
    pub(super) fn from_rules(rules: &MatchedRules) -> Self {
        let defaults = Self::default();
        Self {
            max_file_size: rules.value("max_attachment_file_size", defaults.max_file_size as i64)
                as u64,
            max_count: rules.value("max_attachments_per_message", defaults.max_count as i64)
                as usize,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::api::models::WellKnown;

    #[test]
    fn resolves_attachment_limits_from_matching_discovery_rules() {
        let discovery: WellKnown = serde_json::from_value(json!({
            "api_code_version": 1,
            "endpoints": {
                "api": "https://example.test/api",
                "media": "https://example.test/media",
                "gateway": "wss://example.test/gateway"
            },
            "limits": {
                "version": 2,
                "rules": [
                    {
                        "id": "premium",
                        "filters": { "traits": ["premium"] },
                        "overrides": {
                            "max_attachment_file_size": 524288000,
                            "max_attachments_per_message": 12
                        }
                    },
                    {
                        "id": "guild",
                        "filters": { "traits": ["premium"], "guildFeatures": ["UPLOADS"] },
                        "overrides": {
                            "max_attachment_file_size": -1,
                            "max_attachments_per_message": 15
                        }
                    },
                    {
                        "id": "default",
                        "overrides": { "max_attachments_per_message": 4 }
                    }
                ]
            }
        }))
        .unwrap();
        let limits = discovery.limits.unwrap();
        let resolve = |traits: &[String], features: &[String]| {
            AttachmentLimits::from_rules(&limits.matching(traits, features))
        };

        assert_eq!(
            resolve(&[], &["UPLOADS".into()]),
            AttachmentLimits {
                max_file_size: 25 * 1024 * 1024,
                max_count: 4,
            }
        );
        assert_eq!(
            resolve(&["premium".into()], &[]),
            AttachmentLimits {
                max_file_size: 500 * 1024 * 1024,
                max_count: 12,
            }
        );
        assert_eq!(
            resolve(&["premium".into()], &["UPLOADS".into()]),
            AttachmentLimits {
                max_file_size: 500 * 1024 * 1024,
                max_count: 15,
            }
        );
    }
}
