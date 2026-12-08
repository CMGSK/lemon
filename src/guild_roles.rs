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
                        this.roles = Arc::new(Roles::new(roles));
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
}

impl Roles {
    pub fn new(roles: Vec<GuildRole>) -> Self {
        Self {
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
}
