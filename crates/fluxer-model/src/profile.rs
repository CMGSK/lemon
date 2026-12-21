use jiff::Timestamp;
use serde::Deserialize;

use crate::{RoleId, User};

/// The member shows no banner in this guild, not even their own.
const BANNER_UNSET: u32 = 1 << 1;

/// Someone's profile as one guild sees it.
#[derive(Debug, Deserialize)]
pub struct Profile {
    pub user: User,
    user_profile: ProfileDetails,
    /// `None` once they left the guild.
    #[serde(rename = "guild_member")]
    pub member: Option<ProfileMember>,
    /// What they changed for this guild.
    guild_member_profile: Option<ProfileDetails>,
}

#[derive(Debug, Default, Deserialize)]
struct ProfileDetails {
    bio: Option<String>,
    pronouns: Option<String>,
    banner: Option<String>,
    accent_color: Option<u32>,
}

#[derive(Debug, Deserialize)]
pub struct ProfileMember {
    pub nick: Option<String>,
    #[serde(default)]
    pub roles: Vec<RoleId>,
    pub joined_at: Timestamp,
    profile_flags: Option<u32>,
}

#[derive(Debug, PartialEq)]
pub enum ProfileBanner<'a> {
    User(&'a str),
    /// Uploaded for one guild.
    Guild(&'a str),
}

impl Profile {
    pub fn display_name(&self) -> &str {
        let nick = self
            .member
            .as_ref()
            .and_then(|member| member.nick.as_deref());
        self.user.nick_or_display_name(nick)
    }

    pub fn bio(&self) -> Option<&str> {
        self.text(|details| details.bio.as_deref())
    }

    pub fn pronouns(&self) -> Option<&str> {
        self.text(|details| details.pronouns.as_deref())
    }

    /// The color they picked, or else their avatar's.
    pub fn color(&self) -> Option<u32> {
        self.guild_member_profile
            .as_ref()
            .and_then(|details| details.accent_color)
            .or(self.user_profile.accent_color)
            .or(self.user.avatar_color)
    }

    pub fn banner(&self) -> Option<ProfileBanner<'_>> {
        let unset = self
            .member
            .as_ref()
            .and_then(|member| member.profile_flags)
            .is_some_and(|flags| flags & BANNER_UNSET != 0);
        if unset {
            return None;
        }
        let guild = self
            .guild_member_profile
            .as_ref()
            .and_then(|details| details.banner.as_deref());
        guild.map(ProfileBanner::Guild).or_else(|| {
            let user = self.user_profile.banner.as_deref();
            user.map(ProfileBanner::User)
        })
    }

    fn text(&self, field: impl Fn(&ProfileDetails) -> Option<&str>) -> Option<&str> {
        self.guild_member_profile
            .as_ref()
            .and_then(&field)
            .or_else(|| field(&self.user_profile))
            .map(str::trim)
            .filter(|text| !text.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn profile(member: serde_json::Value, guild: serde_json::Value) -> Profile {
        serde_json::from_value(json!({
            "user": {"id": "1", "username": "aria", "global_name": "Aria", "avatar_color": 3},
            "user_profile": {
                "bio": "hi", "pronouns": "", "banner": "own", "accent_color": null
            },
            "guild_member": member,
            "guild_member_profile": guild,
        }))
        .unwrap()
    }

    #[test]
    fn a_guild_overrides_only_what_was_changed_for_it() {
        let member = json!({
            "nick": "Ari", "roles": ["7"], "joined_at": "2026-02-01T10:00:00.000Z"
        });
        let here = profile(
            member.clone(),
            json!({"bio": null, "pronouns": "she/her", "banner": "here", "accent_color": 5}),
        );
        assert_eq!(here.display_name(), "Ari");
        assert_eq!(here.bio(), Some("hi"));
        assert_eq!(here.pronouns(), Some("she/her"));
        assert_eq!(here.color(), Some(5));
        assert_eq!(here.banner(), Some(ProfileBanner::Guild("here")));

        let elsewhere = profile(member, json!(null));
        assert_eq!(elsewhere.pronouns(), None);
        assert_eq!(elsewhere.color(), Some(3));
        assert_eq!(elsewhere.banner(), Some(ProfileBanner::User("own")));
    }

    #[test]
    fn reads_someone_who_left_or_hides_their_banner() {
        let left = profile(json!(null), json!(null));
        assert_eq!(left.display_name(), "Aria");

        let hidden = profile(
            json!({"joined_at": "2026-02-01T10:00:00.000Z", "profile_flags": 2}),
            json!(null),
        );
        assert_eq!(hidden.banner(), None);
    }
}
