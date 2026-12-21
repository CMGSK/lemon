use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::{App, AsyncApp, Context, Entity, Task, WeakEntity};

use crate::members::member_directory::MemberDirectory;
use crate::runtime::spawn_cancellable;
use fluxer_client::Session;
use fluxer_model::{
    GuildId, GuildRole, OverwriteTarget, PermissionOverwrite, Permissions, RoleChange, RoleId,
    UserId,
};

/// Everything that decides what we may do in one guild channel.
#[derive(Clone)]
pub struct ChannelPermissions {
    pub guild: GuildId,
    pub me: UserId,
    pub owner_id: Option<UserId>,
    /// Our permissions in the guild as the server last said, for while our
    /// roles aren't known.
    pub guild_permissions: Option<Permissions>,
    pub overwrites: Arc<[PermissionOverwrite]>,
    pub roles: Entity<GuildRoles>,
    /// Knows our roles, and the owner when `owner_id` doesn't.
    pub directory: Entity<MemberDirectory>,
}

impl ChannelPermissions {
    /// Whether we have `permission` in this channel.
    pub fn can(&self, permission: Permissions, cx: &App) -> bool {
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

    pub fn change(&mut self, change: &RoleChange, cx: &mut Context<Self>) {
        if self.request.is_some() {
            // The answer on its way may have left before this.
            self.request = None;
            self.load(cx);
        }
        if self.roles.loaded {
            let mut roles = self.roles.by_id.values().cloned().collect();
            change.apply(&mut roles);
            self.roles = Arc::new(Roles::new(&self.guild, roles));
            cx.notify();
        }
    }

    /// Fetches the roles unless they are loaded or loading, so a failed fetch
    /// is retried by the next caller.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        if self.roles.loaded || self.request.is_some() {
            return;
        }
        let (session, guild) = (self.session.clone(), self.guild);
        self.request = Some(
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                let fetch = async move { session.roles(&guild).await };
                let result = spawn_cancellable(fetch).await;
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
    by_id: HashMap<RoleId, GuildRole>,
    /// Highest first, without @everyone, whose id is the guild's.
    mentionable: Vec<GuildRole>,
    /// Every non-@everyone role highest first, for users with MENTION_EVERYONE.
    non_everyone: Vec<GuildRole>,
}

impl Roles {
    pub fn new(guild: &GuildId, roles: Vec<GuildRole>) -> Self {
        let mut non_everyone: Vec<GuildRole> = roles
            .iter()
            .filter(|role| role.id != RoleId::everyone(*guild))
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
            by_id: roles.into_iter().map(|role| (role.id, role)).collect(),
        }
    }

    pub fn get(&self, id: RoleId) -> Option<&GuildRole> {
        self.by_id.get(&id)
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
        my_roles: Option<&[RoleId]>,
        fallback: Option<Permissions>,
    ) -> Permissions {
        let everyone = self
            .by_id
            .get(&RoleId::everyone(*guild))
            .map_or(Permissions::empty(), |role| role.permissions);
        if self.loaded
            && let Some(my_roles) = my_roles
        {
            return my_roles
                .iter()
                .filter_map(|id| self.by_id.get(id))
                .fold(everyone, |bits, role| bits | role.permissions);
        }
        fallback.unwrap_or(everyone)
    }

    /// Whether `me` has `permission` in a channel with `overwrites`,
    #[allow(clippy::too_many_arguments)]
    pub fn can(
        &self,
        permission: Permissions,
        guild: &GuildId,
        owner_id: Option<&UserId>,
        me: &UserId,
        my_roles: Option<&[RoleId]>,
        fallback_guild_perms: Option<Permissions>,
        overwrites: &[PermissionOverwrite],
    ) -> bool {
        if owner_id == Some(me) {
            return true;
        }
        if !self.loaded && fallback_guild_perms.is_none() {
            return false;
        }
        let mut perms = self.guild_permissions(guild, my_roles, fallback_guild_perms);

        if perms.contains(Permissions::ADMINISTRATOR) {
            return true;
        }

        let everyone = OverwriteTarget::Role(RoleId::everyone(*guild));
        if let Some(everyone) = overwrites.iter().find(|ow| ow.target == everyone) {
            perms = everyone.apply(perms);
        }
        if let Some(my_roles) = my_roles {
            let (mut allow, mut deny) = (Permissions::empty(), Permissions::empty());
            for ow in overwrites {
                if let OverwriteTarget::Role(role) = ow.target
                    && my_roles.contains(&role)
                {
                    allow |= ow.allow;
                    deny |= ow.deny;
                }
            }
            perms = (perms - deny) | allow;
        }
        let mine = OverwriteTarget::Member(*me);
        if let Some(member) = overwrites.iter().find(|ow| ow.target == mine) {
            perms = member.apply(perms);
        }

        perms.intersects(permission)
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
        permissions: Permissions,
    ) -> GuildRole {
        serde_json::from_value(json!({
            "id": id,
            "name": name,
            "color": 0,
            "position": position,
            "mentionable": mentionable,
            "permissions": permissions.bits().to_string(),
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
        assert_eq!(
            roles.get(RoleId::new(4)).map(|r| r.name.as_str()),
            Some("muted")
        );
    }

    #[test]
    fn checks_any_permission_the_same_way() {
        let guild = GuildId::new(1);
        let (me, owner) = (UserId::new(42), UserId::new(99));
        let roles = Roles::new(
            &guild,
            vec![
                role_with_perms("1", "@everyone", 0, false, Permissions::empty()),
                role_with_perms("2", "mods", 1, false, Permissions::MANAGE_MESSAGES),
            ],
        );
        let can = |my_roles: &[RoleId]| {
            roles.can(
                Permissions::MANAGE_MESSAGES,
                &guild,
                Some(&owner),
                &me,
                Some(my_roles),
                None,
                &[],
            )
        };
        assert!(!can(&[]));
        assert!(can(&[RoleId::new(2)]));
        // Managing messages doesn't let one mention everyone.
        assert!(!roles.can(
            Permissions::MENTION_EVERYONE,
            &guild,
            Some(&owner),
            &me,
            Some(&[RoleId::new(2)]),
            None,
            &[],
        ));
    }

    #[test]
    fn computes_mention_everyone_from_owner_roles_and_overwrites() {
        let guild = GuildId::new(1);
        let me = UserId::new(42);
        let other = UserId::new(99);
        let roles = Roles::new(
            &guild,
            vec![
                role_with_perms("1", "@everyone", 0, false, Permissions::empty()),
                role_with_perms("2", "pinger", 1, false, Permissions::MENTION_EVERYONE),
                role_with_perms("3", "admin", 5, false, Permissions::ADMINISTRATOR),
            ],
        );
        // Guild owner can always mention everyone.
        assert!(roles.can(
            Permissions::MENTION_EVERYONE,
            &guild,
            Some(&me),
            &me,
            Some(&[]),
            None,
            &[]
        ));
        // Regular member without role cannot.
        assert!(!roles.can(
            Permissions::MENTION_EVERYONE,
            &guild,
            Some(&other),
            &me,
            Some(&[]),
            None,
            &[]
        ));
        // Member with MENTION_EVERYONE role can.
        assert!(roles.can(
            Permissions::MENTION_EVERYONE,
            &guild,
            Some(&other),
            &me,
            Some(&[RoleId::new(2)]),
            None,
            &[],
        ));
        // Channel overwrite denying MENTION_EVERYONE blocks non-admin...
        let deny = PermissionOverwrite {
            target: OverwriteTarget::Role(RoleId::new(1)),
            allow: Permissions::empty(),
            deny: Permissions::MENTION_EVERYONE,
        };
        assert!(!roles.can(
            Permissions::MENTION_EVERYONE,
            &guild,
            Some(&other),
            &me,
            Some(&[RoleId::new(2)]),
            None,
            std::slice::from_ref(&deny),
        ));
        // ...but ADMINISTRATOR bypasses channel overwrites.
        assert!(roles.can(
            Permissions::MENTION_EVERYONE,
            &guild,
            Some(&other),
            &me,
            Some(&[RoleId::new(3)]),
            None,
            std::slice::from_ref(&deny),
        ));
    }
}
