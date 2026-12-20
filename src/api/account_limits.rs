//! What the signed-in account may send in each call: the instance's rules
//! applied to the account's traits and the guild's features, kept current as
//! the gateway reports changes.
use std::collections::HashMap;
use std::sync::Arc;

use super::attachment_limits::AttachmentLimits;
use super::limits::LimitConfig;
use super::models::GuildId;
use super::share_limits::ShareLimits;
use super::voice_bitrate::voice_bitrate;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallLimits {
    pub share: ShareLimits,
    pub mic_bitrate: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmojiLimits {
    pub max_bytes: usize,
    pub slots: usize,
}

pub struct AccountLimits {
    rules: Arc<LimitConfig>,
    traits: Vec<String>,
    guild_features: HashMap<GuildId, Vec<String>>,
}

impl AccountLimits {
    pub fn new(rules: Arc<LimitConfig>, traits: Vec<String>) -> Self {
        Self {
            rules,
            traits,
            guild_features: HashMap::new(),
        }
    }

    /// For a voice channel of `guild` whose `bitrate` setting is given.
    pub fn for_call(&self, guild: &GuildId, channel_bitrate: Option<i64>) -> CallLimits {
        let features = self.features(Some(guild));
        CallLimits {
            share: ShareLimits::from_rules(&self.rules.matching(&self.traits, features)),
            mic_bitrate: voice_bitrate(channel_bitrate, features),
        }
    }

    /// For a channel of `guild`, or a direct message without one.
    pub fn attachments(&self, guild: Option<&GuildId>) -> AttachmentLimits {
        AttachmentLimits::from_rules(&self.rules.matching(&self.traits, self.features(guild)))
    }

    /// How large each of `guild`'s emoji may be, and how many it holds.
    pub fn emoji(&self, guild: &GuildId) -> EmojiLimits {
        let rules = self
            .rules
            .matching(&self.traits, self.features(Some(guild)));
        EmojiLimits {
            max_bytes: rules.value("emoji_max_size", 512 * 1024) as usize,
            slots: rules.value("max_guild_emojis", 500) as usize,
        }
    }

    fn features(&self, guild: Option<&GuildId>) -> &[String] {
        guild
            .and_then(|guild| self.guild_features.get(guild))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn set_rules(&mut self, rules: Arc<LimitConfig>) {
        self.rules = rules;
    }

    pub fn set_traits(&mut self, traits: Vec<String>) {
        self.traits = traits;
    }

    pub fn set_guild_features(&mut self, guild: GuildId, features: Vec<String>) {
        self.guild_features.insert(guild, features);
    }

    /// Features from the guild list, used until the gateway sends fresher ones.
    pub fn know_guild_features(&mut self, guild: &GuildId, features: &[String]) {
        self.guild_features
            .entry(guild.clone())
            .or_insert_with(|| features.to_vec());
    }
}
