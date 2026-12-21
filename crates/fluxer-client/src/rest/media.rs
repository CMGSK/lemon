//! Where the media server keeps avatars, icons, emoji and banners.

use std::sync::Arc;

use fluxer_model::{Guild, GuildId, Profile, ProfileBanner, ReactionEmoji, User, UserId};

#[derive(Clone)]
pub struct Media(Arc<str>);

/// An uploaded image as a still, and as a GIF too when it was uploaded
/// animated.
pub struct ImageUrls {
    pub still: String,
    pub animated: Option<String>,
}

impl ImageUrls {
    /// The image at `base`, named by `hash`, sized to `pixels`.
    fn of(base: &str, hash: &str, pixels: u32) -> Self {
        Self {
            still: format!("{base}.webp?size={pixels}&animated=false"),
            // An `a_` hash marks an animated upload.
            animated: hash
                .starts_with("a_")
                .then(|| format!("{base}.gif?size={pixels}")),
        }
    }
}

const AVATAR_PIXELS: u32 = 80;
const GUILD_ICON_PIXELS: u32 = 96;
const EMOJI_PIXELS: u32 = 64;
const GUILD_BANNER_PIXELS: u32 = 640;
const PROFILE_BANNER_PIXELS: u32 = 600;

impl Media {
    pub fn new(base: &str) -> Self {
        Self(base.trim_end_matches('/').into())
    }

    pub fn avatar(&self, user: &User) -> Option<ImageUrls> {
        Some(self.avatar_for(&user.id, user.avatar.as_deref()?))
    }

    pub fn avatar_for(&self, id: &UserId, hash: &str) -> ImageUrls {
        let base = format!("{}/avatars/{}/{hash}", self.0, id);
        ImageUrls::of(&base, hash, AVATAR_PIXELS)
    }

    pub fn guild_icon(&self, guild: &Guild) -> Option<String> {
        let hash = guild.icon.as_deref()?;
        Some(format!(
            "{}/icons/{}/{hash}.webp?size={GUILD_ICON_PIXELS}&animated=false",
            self.0, guild.id
        ))
    }

    pub fn emoji(&self, emoji: &ReactionEmoji) -> Option<String> {
        Some(self.emoji_image(emoji.id.as_deref()?, emoji.animated, EMOJI_PIXELS))
    }

    pub fn emoji_image(&self, id: &str, animated: bool, pixels: u32) -> String {
        format!(
            "{}/emojis/{id}.webp?size={pixels}&animated={animated}",
            self.0
        )
    }

    pub fn guild_banner(&self, guild: &Guild) -> Option<String> {
        let hash = guild.banner.as_deref()?;
        Some(format!(
            "{}/banners/{}/{hash}.webp?size={GUILD_BANNER_PIXELS}&animated=false",
            self.0, guild.id
        ))
    }

    pub fn profile_banner(&self, profile: &Profile, guild: Option<&GuildId>) -> Option<ImageUrls> {
        let (media, user) = (&self.0, profile.user.id);
        let (path, hash) = match profile.banner()? {
            ProfileBanner::User(hash) => (format!("{media}/banners/{user}/{hash}"), hash),
            ProfileBanner::Guild(hash) => {
                let guild = guild?;
                let path = format!("{media}/guilds/{guild}/users/{user}/banners/{hash}");
                (path, hash)
            }
        };
        Some(ImageUrls::of(&path, hash, PROFILE_BANNER_PIXELS))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn animated_banners_come_as_a_still_and_a_gif() {
        let profile: Profile = serde_json::from_value(json!({
            "user": {"id": "1", "username": "aria"},
            "user_profile": {"bio": null, "pronouns": null, "banner": "a_moves", "accent_color": null},
            "guild_member": null, "guild_member_profile": null,
        }))
        .expect("profile");
        let guild = serde_json::from_value(json!("9")).expect("guild");
        let banner = Media::new("https://media.test/")
            .profile_banner(&profile, Some(&guild))
            .expect("a banner");
        assert_eq!(
            banner.still,
            "https://media.test/banners/1/a_moves.webp?size=600&animated=false"
        );
        assert_eq!(
            banner.animated.as_deref(),
            Some("https://media.test/banners/1/a_moves.gif?size=600")
        );
    }
}
