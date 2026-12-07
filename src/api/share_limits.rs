//! How large, fast and rich a screen share may be.
use super::limits::MatchedRules;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareLimits {
    pub bitrate: u64,
    pub height: u32,
    pub fps: u32,
}

impl ShareLimits {
    pub(super) fn from_rules(rules: &MatchedRules) -> Self {
        let higher_quality = rules.value("feature_higher_video_quality", 0) > 0;
        Self {
            bitrate: rules
                .value("max_screen_share_bitrate", 9_000_000)
                .clamp(1_000_000, 50_000_000) as u64,
            height: if higher_quality {
                2160
            } else {
                rules
                    .value("max_screen_share_resolution", 720)
                    .clamp(720, 2160) as u32
            },
            fps: if higher_quality {
                120
            } else {
                rules
                    .value("max_screen_share_frame_rate", 30)
                    .clamp(30, 120) as u32
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::limits::LimitConfig;
    use crate::api::models::WellKnown;
    use serde_json::{Value, json};

    fn resolve(config: &LimitConfig, traits: &[String], features: &[String]) -> ShareLimits {
        ShareLimits::from_rules(&config.matching(traits, features))
    }

    fn discovery(limits: Value) -> LimitConfig {
        let document: WellKnown = serde_json::from_value(json!({
            "api_code_version": 1,
            "endpoints": {"api": "api", "gateway": "gateway", "media": "media"},
            "limits": limits,
        }))
        .unwrap();
        document.limits.unwrap_or_default()
    }

    #[test]
    fn discovery_resolves_video_limits_for_the_account_and_call_guild() {
        let config = discovery(json!({"version": 2, "rules": [
            {"id":"boost", "filters":{"traits":["Premium"],"guildFeatures":["BOOSTED"]},
             "overrides":{"feature_higher_video_quality":1,"max_screen_share_bitrate":40_000_000}},
            {"id":"first", "overrides":{"max_screen_share_bitrate":15_000_000}},
            {"id":"default", "filters":null, "overrides":{"max_screen_share_bitrate":6_000_000,
                "max_screen_share_frame_rate":60, "max_screen_share_resolution":1440}},
        ]}));
        let base = ShareLimits {
            bitrate: 6_000_000,
            height: 1440,
            fps: 60,
        };
        assert_eq!(resolve(&config, &[], &[]), base);
        assert_eq!(
            resolve(&config, &["premium".into()], &["boosted".into()]),
            base
        );
        assert_eq!(resolve(&config, &[], &["BOOSTED".into()]), base);
        assert_eq!(
            resolve(&config, &["premium".into()], &["BOOSTED".into()]),
            ShareLimits {
                bitrate: 40_000_000,
                height: 2160,
                fps: 120
            }
        );
    }

    #[test]
    fn sparse_wire_rules_expand_defaults_but_legacy_snapshots_only_apply_present_keys() {
        for (field, expected) in [("overrides", 9_000_000), ("limits", 4_000_000)] {
            let config = discovery(json!({"rules":[
                {field:{"max_screen_share_bitrate":4_000_000}},
                {"filters":{"traits":["vip"]},field:{"feature_higher_video_quality":1}}
            ]}));
            assert_eq!(
                resolve(&config, &["VIP".into()], &[]),
                ShareLimits {
                    bitrate: expected,
                    height: 2160,
                    fps: 120
                }
            );
        }
    }

    #[test]
    fn missing_or_unreadable_discovery_limits_use_fluxers_restricted_defaults() {
        for limits in [
            Value::Null,
            json!({"rules": [{"id": "future", "unknown": 1}]}),
        ] {
            assert_eq!(
                resolve(&discovery(limits), &[], &[]),
                ShareLimits {
                    bitrate: 9_000_000,
                    height: 720,
                    fps: 30
                }
            );
        }
    }
}
