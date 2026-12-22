use reqwest::Url;

use fluxer_model::{Guild, GuildId, Profile, ProfileBanner, ReactionEmoji, User, UserId};

use crate::base_url::{BaseUrl, Path};

#[derive(Clone)]
pub struct Media(BaseUrl);

pub struct ImageUrls {
    pub still: String,
    pub animated: Option<String>,
}

const AVATAR_PIXELS: u32 = 80;
const GUILD_ICON_PIXELS: u32 = 96;
const EMOJI_PIXELS: u32 = 64;
const GUILD_BANNER_PIXELS: u32 = 640;
const PROFILE_BANNER_PIXELS: u32 = 600;

impl Media {
    pub fn new(base: &str) -> Option<Self> {
        BaseUrl::parse(base).map(Self)
    }

    pub fn avatar(&self, user: &User) -> Option<ImageUrls> {
        Some(self.avatar_for(&user.id, user.avatar.as_deref()?))
    }

    pub fn avatar_for(&self, id: &UserId, hash: &str) -> ImageUrls {
        self.images(path!["avatars", id], hash, AVATAR_PIXELS)
    }

    pub fn guild_icon(&self, guild: &Guild) -> Option<String> {
        let hash = guild.icon.as_deref()?;
        Some(self.image(path!["icons", guild.id], hash, GUILD_ICON_PIXELS, false))
    }

    pub fn emoji(&self, emoji: &ReactionEmoji) -> Option<String> {
        Some(self.emoji_image(emoji.id.as_deref()?, emoji.animated, EMOJI_PIXELS))
    }

    pub fn emoji_image(&self, id: &str, animated: bool, pixels: u32) -> String {
        self.image(path!["emojis"], id, pixels, animated)
    }

    pub fn guild_banner(&self, guild: &Guild) -> Option<String> {
        let hash = guild.banner.as_deref()?;
        Some(self.image(path!["banners", guild.id], hash, GUILD_BANNER_PIXELS, false))
    }

    pub fn profile_banner(&self, profile: &Profile, guild: Option<&GuildId>) -> Option<ImageUrls> {
        let user = &profile.user.id;
        Some(match profile.banner()? {
            ProfileBanner::User(hash) => {
                self.images(path!["banners", user], hash, PROFILE_BANNER_PIXELS)
            }
            ProfileBanner::Guild(hash) => self.images(
                path!["guilds", guild?, "users", user, "banners"],
                hash,
                PROFILE_BANNER_PIXELS,
            ),
        })
    }

    fn images(&self, folder: Path<'_>, hash: &str, pixels: u32) -> ImageUrls {
        ImageUrls {
            still: self.image(folder, hash, pixels, false),
            animated: hash
                .starts_with("a_")
                .then(|| self.file(folder, &format!("{hash}.gif"), pixels).into()),
        }
    }

    fn image(&self, folder: Path<'_>, name: &str, pixels: u32, animated: bool) -> String {
        let mut url = self.file(folder, &format!("{name}.webp"), pixels);
        url.query_pairs_mut()
            .append_pair("animated", &animated.to_string());
        url.into()
    }

    fn file(&self, folder: Path<'_>, file: &str, pixels: u32) -> Url {
        let mut url = self.0.join(&[folder, path![file]].concat());
        url.query_pairs_mut()
            .append_pair("size", &pixels.to_string());
        url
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
            .expect("a base")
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
