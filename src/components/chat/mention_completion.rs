use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{Context, Entity, Subscription, Task};

use super::mention_query::{MAX_MEMBERS, Query, suggestions};
use super::mention_target::MentionTarget;
use crate::api::{GuildId, MemberSearch, PermissionOverwrite, UserId};
use crate::guild_roles::GuildRoles;
use crate::member_directory::{GuildDirectoryUpdated, MemberDirectory};

/// Typing pauses this long before the server is asked in the background, so a
/// burst of keys makes one search (matching Fluxer's 200ms debounce).
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(200);
/// Identical non-empty queries are not re-requested from the server within this
/// window (matching Fluxer's `MEMBER_FETCH_DEDUPE_MS`).
const FETCH_DEDUPE: Duration = Duration::from_secs(60);

/// Guild and channel permission context for mention completion.
pub struct MentionContext {
    pub guild: GuildId,
    pub me: UserId,
    pub owner_id: Option<UserId>,
    pub guild_permissions: Option<u64>,
    pub overwrites: Arc<[PermissionOverwrite]>,
    pub search: MemberSearch,
    pub roles: Entity<GuildRoles>,
    pub directory: Entity<MemberDirectory>,
}

/// What an `@query` in the composer could mention, and which one is chosen.
pub struct MentionCompletion {
    guild: GuildId,
    me: UserId,
    owner_id: Option<UserId>,
    guild_permissions: Option<u64>,
    overwrites: Arc<[PermissionOverwrite]>,
    search: MemberSearch,
    roles: Entity<GuildRoles>,
    directory: Entity<MemberDirectory>,
    /// Unique non-webhook recent authors in this channel, newest first.
    recent_speakers: Vec<MentionTarget>,
    recent_fetches: HashMap<String, Instant>,
    query: Option<Query>,
    suggestions: Vec<MentionTarget>,
    selected: usize,
    dismissed: bool,
    request: Option<Task<()>>,
    _subscriptions: [Subscription; 2],
}

impl MentionCompletion {
    pub fn new(ctx: MentionContext, cx: &mut Context<Self>) -> Self {
        let guild_for_dir = ctx.guild.clone();
        let subscriptions = [
            cx.observe(&ctx.roles, |this, _, cx| {
                if this.query.is_some() {
                    this.refresh(true, cx);
                }
            }),
            cx.subscribe(
                &ctx.directory,
                move |this, _, event: &GuildDirectoryUpdated, cx| {
                    if event.0 == guild_for_dir && this.query.is_some() {
                        this.refresh(true, cx);
                    }
                },
            ),
        ];
        Self {
            guild: ctx.guild,
            me: ctx.me,
            owner_id: ctx.owner_id,
            guild_permissions: ctx.guild_permissions,
            overwrites: ctx.overwrites,
            search: ctx.search,
            roles: ctx.roles,
            directory: ctx.directory,
            recent_speakers: Vec::new(),
            recent_fetches: HashMap::new(),
            query: None,
            suggestions: Vec::new(),
            selected: 0,
            dismissed: false,
            request: None,
            _subscriptions: subscriptions,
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

    /// Updates the channel's recent speakers (newest first, deduplicated).
    pub fn set_recent_speakers(&mut self, speakers: Vec<MentionTarget>, cx: &mut Context<Self>) {
        if self.recent_speakers == speakers {
            return;
        }
        self.recent_speakers = speakers;
        if self.query.is_some() {
            self.refresh(true, cx);
        }
    }

    /// Promotes a single newly-received tail author to the front of `recent_speakers`
    /// without scanning the full timeline or allocating a `HashSet`.
    pub fn push_recent_speaker(
        &mut self,
        speaker: MentionTarget,
        limit: usize,
        cx: &mut Context<Self>,
    ) {
        if limit == 0 || self.recent_speakers.first() == Some(&speaker) {
            return;
        }
        if let MentionTarget::User { id, .. } = &speaker {
            self.recent_speakers
                .retain(|existing| !matches!(existing, MentionTarget::User { id: other, .. } if other == id));
        }
        self.recent_speakers.insert(0, speaker);
        self.recent_speakers.truncate(limit);
        if self.query.is_some() {
            self.refresh(true, cx);
        }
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
        self.request = self
            .query
            .as_ref()
            .map(|query| query.text.trim())
            .filter(|trimmed| !trimmed.is_empty())
            .and_then(|trimmed| {
                let key = trimmed.to_lowercase();
                let now = Instant::now();
                self.recent_fetches
                    .retain(|_, requested_at| now.duration_since(*requested_at) < FETCH_DEDUPE);
                if self.recent_fetches.contains_key(&key) {
                    return None;
                }
                let search = self.search.clone();
                let query_text = trimmed.to_owned();
                Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SEARCH_DEBOUNCE).await;
                    this.update(cx, |this, _| {
                        this.recent_fetches.insert(key, Instant::now());
                        let _ = search.request(&query_text);
                    })
                    .ok();
                }))
            });
        self.refresh(false, cx);
    }

    pub fn move_selection(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.suggestions.len() as isize;
        if count > 0 {
            self.selected = (self.selected as isize + by).rem_euclid(count) as usize;
            cx.notify();
        }
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        if !self.dismissed {
            self.dismissed = true;
            cx.notify();
        }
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
        self.refresh(false, cx);
        Some((query, target))
    }

    fn refresh(&mut self, preserve_selection: bool, cx: &mut Context<Self>) {
        let previous = preserve_selection
            .then(|| self.suggestions.get(self.selected).cloned())
            .flatten();

        let next = match &self.query {
            Some(query) => {
                let dir = self.directory.read(cx);
                let owner_id = self.owner_id.as_ref().or_else(|| dir.owner_id(&self.guild));
                let my_roles = dir.member_roles(&self.guild, &self.me);
                let roles_data = self.roles.read(cx).roles();
                let can_mention_everyone = roles_data.can_mention_everyone(
                    &self.guild,
                    owner_id,
                    &self.me,
                    my_roles,
                    self.guild_permissions,
                    &self.overwrites,
                );
                let trimmed = query.text.trim();
                let members = if trimmed.is_empty() {
                    let recent: Vec<MentionTarget> = self
                        .recent_speakers
                        .iter()
                        .take(MAX_MEMBERS)
                        .map(|speaker| match speaker {
                            MentionTarget::User { id, .. } => dir
                                .resolve(&self.guild, id)
                                .unwrap_or_else(|| speaker.clone()),
                            other => other.clone(),
                        })
                        .collect();
                    if recent.is_empty() {
                        dir.fallback_members(&self.guild, MAX_MEMBERS)
                    } else {
                        recent
                    }
                } else {
                    dir.search(&self.guild, trimmed, &self.recent_speakers, MAX_MEMBERS)
                };
                suggestions(
                    trimmed,
                    roles_data.mentionable_for(can_mention_everyone),
                    &members,
                    can_mention_everyone,
                )
            }
            None => Vec::new(),
        };

        let next_selected = if let Some(prev) = previous
            && let Some(pos) = next.iter().position(|target| target.same_identity(&prev))
        {
            pos
        } else {
            self.selected.min(next.len().saturating_sub(1))
        };

        if next != self.suggestions || next_selected != self.selected {
            self.suggestions = next;
            self.selected = next_selected;
            cx.notify();
        }
    }
}
