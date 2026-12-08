use std::time::Duration;

use gpui_kit::{Context, Entity, Subscription, Task};

use super::mention_query::{Query, suggestions};
use super::mention_target::MentionTarget;
use crate::api::{Media, MemberSearch, MembersChunk};
use crate::guild_roles::GuildRoles;

/// Typing pauses this long before the server is asked, so a burst of keys
/// makes one search.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);

/// What an `@query` in the composer could mention, and which one is chosen.
pub struct MentionCompletion {
    search: MemberSearch,
    roles: Entity<GuildRoles>,
    query: Option<Query>,
    /// Only the answer to the latest search is shown; older ones are stale.
    nonce: Option<String>,
    members: Vec<MentionTarget>,
    suggestions: Vec<MentionTarget>,
    selected: usize,
    dismissed: bool,
    request: Option<Task<()>>,
    _roles_loaded: Subscription,
}

impl MentionCompletion {
    pub fn new(search: MemberSearch, roles: Entity<GuildRoles>, cx: &mut Context<Self>) -> Self {
        Self {
            search,
            _roles_loaded: cx.observe(&roles, |this, _, cx| this.refresh(cx)),
            roles,
            query: None,
            nonce: None,
            members: Vec::new(),
            suggestions: Vec::new(),
            selected: 0,
            dismissed: false,
            request: None,
        }
    }

    pub fn is_open(&self) -> bool {
        !self.dismissed && self.query.is_some() && !self.suggestions.is_empty()
    }

    pub fn suggestions(&self) -> &[MentionTarget] {
        &self.suggestions
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn query_changed(&mut self, query: Option<Query>, cx: &mut Context<Self>) {
        if query == self.query {
            return;
        }
        let same_text = matches!((&query, &self.query), (Some(a), Some(b)) if a.text == b.text);
        self.query = query;
        if same_text {
            return;
        }
        self.dismissed = false;
        self.selected = 0;
        self.members.clear();
        self.nonce = None;
        self.request = self.query.as_ref().map(|query| {
            let (search, text) = (self.search.clone(), query.text.clone());
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SEARCH_DEBOUNCE).await;
                this.update(cx, |this, _| this.nonce = Some(search.request(&text)))
                    .ok();
            })
        });
        self.refresh(cx);
    }

    pub fn members_found(&mut self, chunk: MembersChunk, media: &Media, cx: &mut Context<Self>) {
        if self.nonce.is_none() || chunk.nonce != self.nonce {
            return;
        }
        self.members = chunk
            .into_members()
            .iter()
            .map(|member| MentionTarget::member(member, media))
            .collect();
        self.refresh(cx);
    }

    pub fn move_selection(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.suggestions.len() as isize;
        if count > 0 {
            self.selected = (self.selected as isize + by).rem_euclid(count) as usize;
            cx.notify();
        }
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.dismissed = true;
        cx.notify();
    }

    /// The query to replace and what replaces it, closing the picker.
    pub fn accept(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<(Query, MentionTarget)> {
        let target = self.suggestions.get(index)?.clone();
        let query = self.query.take()?;
        self.request = None;
        self.nonce = None;
        self.members.clear();
        self.refresh(cx);
        Some((query, target))
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.suggestions = match &self.query {
            Some(query) => suggestions(
                &query.text,
                self.roles.read(cx).roles().mentionable(),
                &self.members,
            ),
            None => Vec::new(),
        };
        self.selected = self.selected.min(self.suggestions.len().saturating_sub(1));
        cx.notify();
    }
}
