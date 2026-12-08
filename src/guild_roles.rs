use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::{AsyncApp, Context, Task, WeakEntity};

use crate::api::{GuildId, GuildRole, Session};
use crate::runtime::RUNTIME;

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
}

impl Roles {
    pub fn new(guild: &GuildId, roles: Vec<GuildRole>) -> Self {
        let mut mentionable: Vec<GuildRole> = roles
            .iter()
            .filter(|role| role.mentionable && role.id != guild.as_str())
            .cloned()
            .collect();
        mentionable.sort_by_key(|role| std::cmp::Reverse(role.position));
        Self {
            mentionable,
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

    pub fn mentionable(&self) -> &[GuildRole] {
        &self.mentionable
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
            .mentionable()
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(names, ["admins", "mods"]);
        assert_eq!(roles.get("4").map(|r| r.name.as_str()), Some("muted"));
    }
}
