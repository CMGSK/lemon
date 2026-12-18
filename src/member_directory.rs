use std::collections::{HashMap, HashSet};

use gpui_kit::{Context, EventEmitter, SharedString};

use crate::api::{
    ChunkPresence, GuildId, GuildMember, Media, MemberListItem, MemberListOp, MemberListUpdate,
    UserId, VoiceState, attach_presences,
};
use crate::components::chat::mention_target::MentionTarget;
use crate::components::presence::Presence;
use crate::components::user_avatar::AvatarSource;

const SCORE_EXACT_PREFIX: u8 = 10;
const SCORE_CONTAINS: u8 = 5;
const SCORE_FUZZY: u8 = 1;

/// Emitted when a guild's cached member directory changes.
pub struct GuildDirectoryUpdated(pub GuildId);

/// Client-side directory of known guild members across guilds, populated from
/// `READY`, `GUILD_CREATE`, `GUILD_MEMBER_LIST_UPDATE`, `GUILD_MEMBERS_CHUNK`,
/// and `VOICE_STATE_UPDATE`. Powers instant local fuzzy mention search without
/// waiting for gateway round-trips.
pub struct MemberDirectory {
    media: Media,
    guilds: HashMap<GuildId, GuildDirectory>,
}

#[derive(Default)]
struct GuildDirectory {
    owner_id: Option<UserId>,
    members: HashMap<UserId, CachedMember>,
}

struct CachedMember {
    id: UserId,
    /// Display name in this guild (nick > global_name > username).
    name: SharedString,
    /// Diacritic-folded lowercase display name for locale-like alphabetical tie-breaks.
    sort_key: String,
    nick: Option<String>,
    global_name: Option<String>,
    username: SharedString,
    avatar_hash: Option<String>,
    avatar: Option<AvatarSource>,
    presence: Presence,
    roles: Vec<String>,
    /// Pre-normalized search forms for nick, global_name, and username.
    forms: Vec<SearchForm>,
}

#[derive(Clone)]
pub(crate) struct SearchForm {
    pub(crate) lower: String,
    pub(crate) stripped: String,
}

impl SearchForm {
    pub(crate) fn new(value: &str) -> Self {
        let lower = value.to_lowercase();
        let stripped = strip_diacritics(&lower);
        Self { lower, stripped }
    }

    pub(crate) fn contains(&self, query: &SearchForm) -> bool {
        self.lower.contains(&query.lower)
            || ((self.stripped != self.lower || query.stripped != query.lower)
                && self.stripped.contains(&query.stripped))
    }

    fn score(&self, query: &SearchForm) -> u8 {
        let needs_stripped = self.stripped != self.lower || query.stripped != query.lower;
        if self.lower.starts_with(&query.lower)
            || (needs_stripped && self.stripped.starts_with(&query.stripped))
        {
            return SCORE_EXACT_PREFIX;
        }
        if self.lower.contains(&query.lower)
            || (needs_stripped && self.stripped.contains(&query.stripped))
        {
            return SCORE_CONTAINS;
        }
        if fuzzy_match(&query.lower, &self.lower)
            || (needs_stripped && fuzzy_match(&query.stripped, &self.stripped))
        {
            return SCORE_FUZZY;
        }
        0
    }
}

impl EventEmitter<GuildDirectoryUpdated> for MemberDirectory {}

impl MemberDirectory {
    pub fn new(media: Media) -> Self {
        Self {
            media,
            guilds: HashMap::new(),
        }
    }

    /// Ingests initial members, presences, voice-state members, and owner id
    /// from a `READY` or `GUILD_CREATE` payload.
    pub fn ingest_guild_snapshot(
        &mut self,
        guild_id: &GuildId,
        owner_id: Option<UserId>,
        mut members: Vec<GuildMember>,
        presences: Vec<ChunkPresence>,
        voice_states: &[VoiceState],
        cx: &mut Context<Self>,
    ) {
        attach_presences(&mut members, presences);
        let entry = self.guilds.entry(guild_id.clone()).or_default();
        let mut changed = false;
        if owner_id.is_some() && entry.owner_id != owner_id {
            entry.owner_id = owner_id;
            changed = true;
        }
        for member in &members {
            changed |= upsert_member(entry, member, &self.media, false);
        }
        for state in voice_states {
            if let Some(member) = &state.member {
                changed |= upsert_member(entry, member, &self.media, true);
            }
        }
        if changed {
            cx.emit(GuildDirectoryUpdated(guild_id.clone()));
        }
    }

    /// Ingests members from a `GUILD_MEMBER_LIST_UPDATE` sync payload.
    pub fn ingest_member_list(&mut self, update: &MemberListUpdate, cx: &mut Context<Self>) {
        let entry = self.guilds.entry(update.guild_id.clone()).or_default();
        let mut changed = false;
        for op in &update.ops {
            if let MemberListOp::Sync { items, .. } = op {
                for item in items {
                    if let MemberListItem::Member(member) = item {
                        changed |= upsert_member(entry, member, &self.media, false);
                    }
                }
            }
        }
        if changed {
            cx.emit(GuildDirectoryUpdated(update.guild_id.clone()));
        }
    }

    /// Ingests members returned by a `GUILD_MEMBERS_CHUNK` (op 8) search.
    pub fn ingest_members(
        &mut self,
        guild_id: &GuildId,
        members: &[GuildMember],
        cx: &mut Context<Self>,
    ) {
        if members.is_empty() {
            return;
        }
        let entry = self.guilds.entry(guild_id.clone()).or_default();
        let mut changed = false;
        for member in members {
            changed |= upsert_member(entry, member, &self.media, false);
        }
        if changed {
            cx.emit(GuildDirectoryUpdated(guild_id.clone()));
        }
    }

    /// Ingests a member attached to a `VOICE_STATE_UPDATE`.
    pub fn ingest_voice_state(&mut self, state: &VoiceState, cx: &mut Context<Self>) {
        let (Some(guild_id), Some(member)) = (&state.guild_id, &state.member) else {
            return;
        };
        let entry = self.guilds.entry(guild_id.clone()).or_default();
        if upsert_member(entry, member, &self.media, true) {
            cx.emit(GuildDirectoryUpdated(guild_id.clone()));
        }
    }

    pub fn owner_id(&self, guild_id: &GuildId) -> Option<&UserId> {
        self.guilds
            .get(guild_id)
            .and_then(|guild| guild.owner_id.as_ref())
    }

    pub fn member_roles(&self, guild_id: &GuildId, user_id: &UserId) -> Option<&[String]> {
        self.guilds
            .get(guild_id)
            .and_then(|guild| guild.members.get(user_id))
            .map(|member| member.roles.as_slice())
    }

    /// Resolves a user id into a guild `MentionTarget` carrying their guild
    /// nickname, live presence, and avatar when known.
    pub fn resolve(&self, guild_id: &GuildId, user_id: &UserId) -> Option<MentionTarget> {
        self.guilds
            .get(guild_id)
            .and_then(|guild| guild.members.get(user_id))
            .map(CachedMember::to_target)
    }

    /// Up to `limit` cached guild members ordered alphabetically by display
    /// name. Used only as a fallback when an empty `@` query has no recent
    /// channel speakers.
    pub fn fallback_members(&self, guild_id: &GuildId, limit: usize) -> Vec<MentionTarget> {
        let Some(guild) = self.guilds.get(guild_id) else {
            return Vec::new();
        };
        let mut members: Vec<&CachedMember> = guild.members.values().collect();
        members.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));
        members
            .into_iter()
            .take(limit)
            .map(CachedMember::to_target)
            .collect()
    }

    /// Fuzzy-searches cached guild members (plus any `extra_speakers` not yet in
    /// the directory), matching Fluxer's `MemberSearchWorker`:
    /// exact prefix (10) > substring contains (5) > fuzzy subsequence (1),
    /// tie-broken alphabetically by display name.
    pub fn search(
        &self,
        guild_id: &GuildId,
        query: &str,
        extra_speakers: &[MentionTarget],
        limit: usize,
    ) -> Vec<MentionTarget> {
        let trimmed = query.trim();
        if trimmed.is_empty() || limit == 0 {
            return Vec::new();
        }
        let needle = SearchForm::new(trimmed);
        let mut hits: Vec<(u8, String, MentionTarget)> = Vec::new();
        let mut seen: HashSet<&UserId> = HashSet::new();

        if let Some(guild) = self.guilds.get(guild_id) {
            for member in guild.members.values() {
                seen.insert(&member.id);
                let best = member
                    .forms
                    .iter()
                    .map(|form| form.score(&needle))
                    .max()
                    .unwrap_or(0);
                if best > 0 {
                    hits.push((best, member.sort_key.clone(), member.to_target()));
                }
            }
        }

        for speaker in extra_speakers {
            let MentionTarget::User {
                id, name, username, ..
            } = speaker
            else {
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            let name_form = SearchForm::new(name);
            let mut best = name_form.score(&needle);
            if !username.is_empty() && username.as_ref() != name.as_ref() {
                best = best.max(SearchForm::new(username).score(&needle));
            }
            if best > 0 {
                hits.push((best, name_form.stripped, speaker.clone()));
            }
        }

        hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        hits.into_iter()
            .take(limit)
            .map(|(_, _, target)| target)
            .collect()
    }
}

impl CachedMember {
    fn to_target(&self) -> MentionTarget {
        MentionTarget::User {
            id: self.id.clone(),
            name: self.name.clone(),
            username: self.username.clone(),
            avatar: self.avatar.clone(),
            presence: self.presence,
        }
    }
}

fn build_search_forms(
    nick: Option<&str>,
    global_name: Option<&str>,
    username: &str,
) -> Vec<SearchForm> {
    let mut forms = Vec::with_capacity(3);
    if let Some(nick) = nick {
        forms.push(SearchForm::new(nick));
    }
    if let Some(global) = global_name {
        forms.push(SearchForm::new(global));
    }
    if !username.is_empty() {
        forms.push(SearchForm::new(username));
    }
    forms
}

/// Inserts or updates a cached guild member, returning `true` only when the
/// stored entry actually changed (so unchanged re-syncs skip `SearchForm`
/// rebuilds and `GuildDirectoryUpdated` emissions).
fn upsert_member(
    guild: &mut GuildDirectory,
    member: &GuildMember,
    media: &Media,
    preserve_presence_if_missing: bool,
) -> bool {
    let nick = member.nick.as_deref().filter(|s| !s.is_empty());
    let global_name = member.user.global_name.as_deref().filter(|s| !s.is_empty());
    let username = member.user.username.as_str();
    let avatar_hash = member.user.avatar.as_deref();

    if let Some(existing) = guild.members.get_mut(&member.user.id) {
        let presence = if preserve_presence_if_missing && member.presence.is_none() {
            existing.presence
        } else {
            Presence::of(member)
        };
        let names_same = existing.username.as_ref() == username
            && existing.nick.as_deref() == nick
            && existing.global_name.as_deref() == global_name;
        let avatar_same = existing.avatar_hash.as_deref() == avatar_hash;
        let presence_same = existing.presence == presence;
        let roles_same = existing.roles == member.roles;
        if names_same && avatar_same && presence_same && roles_same {
            return false;
        }
        if !names_same {
            let name_str = member.display_name();
            existing.name = name_str.to_owned().into();
            existing.sort_key = strip_diacritics(&name_str.to_lowercase());
            existing.nick = nick.map(str::to_owned);
            existing.global_name = global_name.map(str::to_owned);
            existing.username = member.user.username.clone().into();
            existing.forms = build_search_forms(nick, global_name, username);
        }
        if !avatar_same {
            existing.avatar_hash = member.user.avatar.clone();
            existing.avatar = media.avatar(&member.user).map(Into::into);
        }
        if !presence_same {
            existing.presence = presence;
        }
        if !roles_same {
            existing.roles.clone_from(&member.roles);
        }
        return true;
    }

    let presence = if preserve_presence_if_missing && member.presence.is_none() {
        Presence::Offline
    } else {
        Presence::of(member)
    };
    let name_str = member.display_name();
    let cached = CachedMember {
        id: member.user.id.clone(),
        name: name_str.to_owned().into(),
        sort_key: strip_diacritics(&name_str.to_lowercase()),
        nick: nick.map(str::to_owned),
        global_name: global_name.map(str::to_owned),
        username: member.user.username.clone().into(),
        avatar_hash: member.user.avatar.clone(),
        avatar: media.avatar(&member.user).map(Into::into),
        presence,
        roles: member.roles.clone(),
        forms: build_search_forms(nick, global_name, username),
    };
    guild.members.insert(member.user.id.clone(), cached);
    true
}

/// True when every character of `needle` appears in order in `haystack`
/// (Fluxer's `MemberSearchWorker.fuzzyMatch`).
pub(crate) fn fuzzy_match(needle: &str, haystack: &str) -> bool {
    let mut needle_chars = needle.chars();
    let Some(mut want) = needle_chars.next() else {
        return true;
    };
    for got in haystack.chars() {
        if got == want {
            match needle_chars.next() {
                Some(next) => want = next,
                None => return true,
            }
        }
    }
    false
}

/// Strips combining diacritical marks and folds common precomposed Latin
/// accented characters so `"jose"` matches `"José"` and `"nino"` matches `"niño"`.
fn strip_diacritics(lower: &str) -> String {
    let mut out = String::with_capacity(lower.len());
    for ch in lower.chars() {
        if ('\u{0300}'..='\u{036f}').contains(&ch) {
            continue;
        }
        let folded = match ch {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
            'ď' | 'đ' => 'd',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
            'ĥ' | 'ħ' => 'h',
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
            'ĵ' => 'j',
            'ķ' => 'k',
            'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
            'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
            'ŕ' | 'ŗ' | 'ř' => 'r',
            'ś' | 'ŝ' | 'ş' | 'š' => 's',
            'ţ' | 'ť' | 'ŧ' => 't',
            'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
            'ŵ' => 'w',
            'ý' | 'ÿ' | 'ŷ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            other => other,
        };
        out.push(folded);
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn member(
        id: &str,
        username: &str,
        global_name: Option<&str>,
        nick: Option<&str>,
    ) -> GuildMember {
        serde_json::from_value(json!({
            "user": {
                "id": id,
                "username": username,
                "global_name": global_name,
            },
            "nick": nick,
            "roles": [],
        }))
        .expect("member")
    }

    #[test]
    fn fuzzy_search_finds_subsequence_and_ranks_like_fluxer() {
        let mut dir = MemberDirectory::new(Media::new("https://media.test/"));
        let guild = GuildId::new("g1");
        let entry = dir.guilds.entry(guild.clone()).or_default();
        for m in [
            member("1", "Jerry", Some("Jerry"), Some("mandarina zurrandosela")),
            member("2", "mario", None, None),
            member("3", "calamardo", None, None),
            member("4", "ame", None, None),
        ] {
            upsert_member(entry, &m, &dir.media, false);
        }

        let hits = dir.search(&guild, "mar", &[], 10);
        let names: Vec<&str> = hits.iter().map(MentionTarget::name).collect();
        // Prefix ("mario") > contains ("calamardo") > fuzzy subsequence ("mandarina zurrandosela")
        assert_eq!(names, ["mario", "calamardo", "mandarina zurrandosela"]);
    }

    #[test]
    fn matches_diacritics_and_extra_speakers_without_duplicates() {
        let mut dir = MemberDirectory::new(Media::new("https://media.test/"));
        let guild = GuildId::new("g1");
        let entry = dir.guilds.entry(guild.clone()).or_default();
        upsert_member(
            entry,
            &member("1", "jose", Some("José"), None),
            &dir.media,
            false,
        );

        let extra = [
            MentionTarget::User {
                id: UserId::new("1"),
                name: "José".into(),
                username: "jose".into(),
                avatar: None,
                presence: Presence::Offline,
            },
            MentionTarget::User {
                id: UserId::new("2"),
                name: "joselito".into(),
                username: "joselito".into(),
                avatar: None,
                presence: Presence::Offline,
            },
        ];

        let hits = dir.search(&guild, "jose", &extra, 10);
        let names: Vec<&str> = hits.iter().map(MentionTarget::name).collect();
        assert_eq!(names, ["José", "joselito"]);
    }
}
