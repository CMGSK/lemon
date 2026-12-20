use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::{App, AsyncApp, Context, Entity, Task, WeakEntity};

use crate::api::{GuildId, GuildRole, PermissionOverwrite, Session, UserId};
use crate::member_directory::MemberDirectory;
use crate::runtime::RUNTIME;

const ADMINISTRATOR: u64 = 1 << 3;
/// Delete others' messages.
pub const MANAGE_MESSAGES: u64 = 1 << 13;
pub const MENTION_EVERYONE: u64 = 1 << 17;

/// Everything that decides what we may do in one guild channel.
#[derive(Clone)]
pub struct ChannelPermissions {
    pub guild: GuildId,
    pub me: UserId,
    pub owner_id: Option<UserId>,
    /// Our permissions in the guild as the server last said, for while our
    /// roles aren't known.
    pub guild_permissions: Option<u64>,
    pub overwrites: Arc<[PermissionOverwrite]>,
    pub roles: Entity<GuildRoles>,
    /// Knows our roles, and the owner when `owner_id` doesn't.
    pub directory: Entity<MemberDirectory>,
}

impl ChannelPermissions {
    /// Whether we have `permission` in this channel.
    pub fn can(&self, permission: u64, cx: &App) -> bool {
        let directory = self.directory.read(cx);
        let owner_id = self
            .owner_id
            .as_ref()
            .or_else(|| directory.owner_id(&self.guild));
        self.roles.read(cx).roles().can(
            permission,
            &self.guild,
            owner_id,
            &self.me,
            directory.member_roles(&self.guild, &self.me),
            self.guild_permissions,
            &self.overwrites,
        )
    }
}

/// A guild's roles, shared by the member list, message labels and mentions.
pub struct GuildRoles {
    session: Session,
    guild: GuildId,
    roles: Arc<Roles>,
    request: Option<Task<()>>,
}

impl GuildRoles {
    pub fn new(session: Session, guild: GuildId) -> Self {
        Self {
            session,
            guild,
            roles: Arc::default(),
            request: None,
        }
    }

    pub fn roles(&self) -> &Arc<Roles> {
        &self.roles
    }

    /// Seeds roles straight from a `READY` or `GUILD_CREATE` gateway snapshot so
    /// mentions and role colors don't wait for an HTTP round-trip.
    pub fn seed(&mut self, roles: Vec<GuildRole>, cx: &mut Context<Self>) {
        if roles.is_empty() {
            return;
        }
        self.request = None;
        self.roles = Arc::new(Roles::new(&self.guild, roles));
        cx.notify();
    }

    /// Fetches the roles unless they are loaded or loading, so a failed fetch
    /// is retried by the next caller.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        if self.roles.loaded || self.request.is_some() {
            return;
        }
        let (session, guild) = (self.session.clone(), self.guild.clone());
        self.request = Some(
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                let fetch = async move { session.roles(&guild).await };
                let result = RUNTIME.spawn(fetch).await;
                this.update(cx, |this, cx| {
                    this.request = None;
                    if let Ok(Ok(roles)) = result {
                        this.roles = Arc::new(Roles::new(&this.guild, roles));
                        cx.notify();
                    }
                })
                .ok();
            }),
        );
    }
}

#[derive(Default)]
pub struct Roles {
    loaded: bool,
    by_id: HashMap<String, GuildRole>,
    /// Highest first, without @everyone, whose id is the guild's.
    mentionable: Vec<GuildRole>,
    /// Every non-@everyone role highest first, for users with MENTION_EVERYONE.
    non_everyone: Vec<GuildRole>,
}

impl Roles {
    pub fn new(guild: &GuildId, roles: Vec<GuildRole>) -> Self {
        let mut non_everyone: Vec<GuildRole> = roles
            .iter()
            .filter(|role| role.id != guild.as_str())
            .cloned()
            .collect();
        non_everyone.sort_by_key(|role| std::cmp::Reverse(role.position));
        let mentionable: Vec<GuildRole> = non_everyone
            .iter()
            .filter(|role| role.mentionable)
            .cloned()
            .collect();
        Self {
            mentionable,
            non_everyone,
            loaded: true,
            by_id: roles
                .into_iter()
                .map(|role| (role.id.clone(), role))
                .collect(),
        }
    }

    pub fn get(&self, id: &str) -> Option<&GuildRole> {
        self.by_id.get(id)
    }

    /// Roles this user can mention: all non-@everyone roles when they have
    /// `MENTION_EVERYONE`, otherwise only roles flagged `mentionable`.
    pub fn mentionable_for(&self, can_mention_everyone: bool) -> &[GuildRole] {
        if can_mention_everyone {
            &self.non_everyone
        } else {
            &self.mentionable
        }
    }

    pub fn guild_permissions(
        &self,
        guild: &GuildId,
        my_roles: Option<&[String]>,
        fallback: Option<u64>,
    ) -> u64 {
        let everyone = self
            .by_id
            .get(guild.as_str())
            .map_or(0, GuildRole::permission_bits);
        if self.loaded
            && let Some(my_roles) = my_roles
        {
            return my_roles
                .iter()
                .filter_map(|id| self.by_id.get(id))
                .fold(everyone, |bits, role| bits | role.permission_bits());
        }
        fallback.unwrap_or(everyone)
    }

    /// Whether `me` has `permission` in a channel with `overwrites`,
    #[allow(clippy::too_many_arguments)]
    pub fn can(
        &self,
        permission: u64,
        guild: &GuildId,
        owner_id: Option<&UserId>,
        me: &UserId,
        my_roles: Option<&[String]>,
        fallback_guild_perms: Option<u64>,
        overwrites: &[PermissionOverwrite],
    ) -> bool {
        if owner_id == Some(me) {
            return true;
        }
        if !self.loaded && fallback_guild_perms.is_none() {
            return false;
        }
        let mut perms = self.guild_permissions(guild, my_roles, fallback_guild_perms);

        if (perms & ADMINISTRATOR) != 0 {
            return true;
        }

        if let Some(everyone) = overwrites.iter().find(|ow| ow.id == guild.as_str()) {
            perms = (perms & !everyone.deny_bits()) | everyone.allow_bits();
        }
        if let Some(my_roles) = my_roles {
            let (mut allow, mut deny) = (0u64, 0u64);
            for ow in overwrites.iter().filter(|ow| ow.kind == 0) {
                if my_roles.iter().any(|id| id == &ow.id) {
                    allow |= ow.allow_bits();
                    deny |= ow.deny_bits();
                }
            }
            perms = (perms & !deny) | allow;
        }
        if let Some(member) = overwrites
            .iter()
            .find(|ow| ow.kind == 1 && ow.id == me.as_str())
        {
            perms = (perms & !member.deny_bits()) | member.allow_bits();
        }

        (perms & permission) != 0
    }

    pub fn member_color(&self, member_roles: &[String]) -> Option<u32> {
        member_roles
            .iter()
            .filter_map(|id| self.get(id))
            .filter(|role| role.color != 0)
            .max_by(|a, b| {
                a.position
                    .cmp(&b.position)
                    .then_with(|| b.id.len().cmp(&a.id.len()))
                    .then_with(|| b.id.cmp(&a.id))
            })
            .map(|role| role.color)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn role(id: &str, name: &str, position: i32, mentionable: bool) -> GuildRole {
        serde_json::from_value(json!({
            "id": id, "name": name, "color": 0, "position": position, "mentionable": mentionable,
        }))
        .expect("role")
    }

    fn role_with_perms(
        id: &str,
        name: &str,
        position: i32,
        mentionable: bool,
        permissions: u64,
    ) -> GuildRole {
        serde_json::from_value(json!({
            "id": id,
            "name": name,
            "color": 0,
            "position": position,
            "mentionable": mentionable,
            "permissions": permissions.to_string(),
        }))
        .expect("role")
    }

    #[test]
    fn suggests_mentionable_roles_highest_first_without_everyone() {
        let guild: GuildId = serde_json::from_value(json!("1")).expect("guild");
        let roles = Roles::new(
            &guild,
            vec![
                role("1", "@everyone", 0, true),
                role("2", "mods", 1, true),
                role("3", "admins", 5, true),
                role("4", "muted", 3, false),
            ],
        );
        let names: Vec<_> = roles
            .mentionable_for(false)
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(names, ["admins", "mods"]);
        let all_names: Vec<_> = roles
            .mentionable_for(true)
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(all_names, ["admins", "muted", "mods"]);
        assert_eq!(roles.get("4").map(|r| r.name.as_str()), Some("muted"));
    }

    #[test]
    fn checks_any_permission_the_same_way() {
        let guild = GuildId::new("1");
        let (me, owner) = (UserId::new("42"), UserId::new("99"));
        let roles = Roles::new(
            &guild,
            vec![
                role_with_perms("1", "@everyone", 0, false, 0),
                role_with_perms("2", "mods", 1, false, MANAGE_MESSAGES),
            ],
        );
        let can = |my_roles: &[String]| {
            roles.can(
                MANAGE_MESSAGES,
                &guild,
                Some(&owner),
                &me,
                Some(my_roles),
                None,
                &[],
            )
        };
        assert!(!can(&[]));
        assert!(can(&["2".to_owned()]));
        // Managing messages doesn't let one mention everyone.
        assert!(!roles.can(
            MENTION_EVERYONE,
            &guild,
            Some(&owner),
            &me,
            Some(&["2".to_owned()]),
            None,
            &[],
        ));
    }

    #[test]
    fn computes_mention_everyone_from_owner_roles_and_overwrites() {
        let guild = GuildId::new("1");
        let me = UserId::new("42");
        let other = UserId::new("99");
        let roles = Roles::new(
            &guild,
            vec![
                role_with_perms("1", "@everyone", 0, false, 0),
                role_with_perms("2", "pinger", 1, false, MENTION_EVERYONE),
                role_with_perms("3", "admin", 5, false, ADMINISTRATOR),
            ],
        );
        // Guild owner can always mention everyone.
        assert!(roles.can(
            MENTION_EVERYONE,
            &guild,
            Some(&me),
            &me,
            Some(&[]),
            None,
            &[]
        ));
        // Regular member without role cannot.
        assert!(!roles.can(
            MENTION_EVERYONE,
            &guild,
            Some(&other),
            &me,
            Some(&[]),
            None,
            &[]
        ));
        // Member with MENTION_EVERYONE role can.
        assert!(roles.can(
            MENTION_EVERYONE,
            &guild,
            Some(&other),
            &me,
            Some(&["2".to_owned()]),
            None,
            &[],
        ));
        // Channel overwrite denying MENTION_EVERYONE blocks non-admin...
        let deny = PermissionOverwrite {
            id: "1".to_owned(),
            kind: 0,
            allow: None,
            deny: Some(MENTION_EVERYONE.to_string()),
        };
        assert!(!roles.can(
            MENTION_EVERYONE,
            &guild,
            Some(&other),
            &me,
            Some(&["2".to_owned()]),
            None,
            std::slice::from_ref(&deny),
        ));
        // ...but ADMINISTRATOR bypasses channel overwrites.
        assert!(roles.can(
            MENTION_EVERYONE,
            &guild,
            Some(&other),
            &me,
            Some(&["3".to_owned()]),
            None,
            std::slice::from_ref(&deny),
        ));
    }

    #[test]
    fn picks_highest_non_zero_role_color() {
        let colored = |id: &str, position: i32, color: u32| -> GuildRole {
            serde_json::from_value(json!({
                "id": id, "name": id, "color": color, "position": position,
            }))
            .expect("role")
        };
        let guild = GuildId::new("1");
        let roles = Roles::new(
            &guild,
            vec![
                colored("2", 1, 0x112233),
                colored("9", 3, 0xaa00ff),
                colored("10", 3, 0xff0000),
                colored("11", 5, 0),
            ],
        );

        let ids = |xs: &[&str]| xs.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();

        // Ignores color == 0 even at a higher position.
        assert_eq!(roles.member_color(&ids(&["2", "11"])), Some(0x112233));
        // Higher position wins.
        assert_eq!(roles.member_color(&ids(&["2", "10"])), Some(0xff0000));
        // Equal position tie-breaks by smallest snowflake id ("9" < "10").
        assert_eq!(roles.member_color(&ids(&["10", "9"])), Some(0xaa00ff));
        // Returns None when only uncolored or unknown roles are present.
        assert_eq!(roles.member_color(&ids(&["11", "999"])), None);
        assert_eq!(roles.member_color(&[]), None);
    }
}
