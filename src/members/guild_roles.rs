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

#[derive(Clone)]
pub struct ChannelPermissions {
    pub guild: GuildId,
    pub me: UserId,
    pub owner_id: Option<UserId>,
    pub guild_permissions: Option<Permissions>,
    pub overwrites: Arc<[PermissionOverwrite]>,
    pub roles: Entity<GuildRoles>,
    pub directory: Entity<MemberDirectory>,
}

impl ChannelPermissions {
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
    mentionable: Vec<GuildRole>,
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

    pub fn member_color(&self, member_roles: &[RoleId]) -> Option<u32> {
        member_roles
            .iter()
            .filter_map(|&id| self.get(id))
            .filter(|role| role.color != 0)
            .max_by(|a, b| a.position.cmp(&b.position).then_with(|| b.id.cmp(&a.id)))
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
        assert!(roles.can(
            Permissions::MENTION_EVERYONE,
            &guild,
            Some(&me),
            &me,
            Some(&[]),
            None,
            &[]
        ));
        assert!(!roles.can(
            Permissions::MENTION_EVERYONE,
            &guild,
            Some(&other),
            &me,
            Some(&[]),
            None,
            &[]
        ));
        assert!(roles.can(
            Permissions::MENTION_EVERYONE,
            &guild,
            Some(&other),
            &me,
            Some(&[RoleId::new(2)]),
            None,
            &[],
        ));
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

    #[test]
    fn picks_highest_non_zero_role_color() {
        let colored = |id: &str, position: i32, color: u32| -> GuildRole {
            serde_json::from_value(json!({
                "id": id, "name": id, "color": color, "position": position,
            }))
            .expect("role")
        };
        let guild = GuildId::new(1);
        let roles = Roles::new(
            &guild,
            vec![
                colored("2", 1, 0x112233),
                colored("9", 3, 0xaa00ff),
                colored("10", 3, 0xff0000),
                colored("11", 5, 0),
            ],
        );

        let color = |ids: &[u64]| {
            let ids: Vec<_> = ids.iter().map(|&id| RoleId::new(id)).collect();
            roles.member_color(&ids)
        };

        assert_eq!(color(&[2, 11]), Some(0x112233));
        assert_eq!(color(&[2, 10]), Some(0xff0000));
        assert_eq!(color(&[10, 9]), Some(0xaa00ff));
        assert_eq!(color(&[11, 999]), None);
        assert_eq!(color(&[]), None);
    }
}
