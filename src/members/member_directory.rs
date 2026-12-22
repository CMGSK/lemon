use std::collections::{HashMap, HashSet};
use std::ops::BitOrAssign;

use gpui_kit::{Context, EventEmitter};

use crate::chat::mention_target::MentionTarget;
use fluxer_client::Media;
use fluxer_model::{
    ChunkPresence, GuildId, GuildMember, MemberListUpdate, RoleId, UserId, VoiceState,
    attach_presences,
};
use lemon_state::Presence;

const SCORE_EXACT_PREFIX: u8 = 10;
const SCORE_CONTAINS: u8 = 5;
const SCORE_FUZZY: u8 = 1;

pub struct GuildDirectoryUpdated(pub GuildId);

pub struct MemberRolesUpdated(pub GuildId);

#[derive(Clone, Copy, Default)]
struct Changes {
    any: bool,
    roles: bool,
}

impl BitOrAssign for Changes {
    fn bitor_assign(&mut self, other: Self) {
        self.any |= other.any;
        self.roles |= other.roles;
    }
}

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
    nick: Option<Box<str>>,
    global_name: Option<Box<str>>,
    username: Box<str>,
    avatar_hash: Option<Box<str>>,
    presence: Presence,
    roles: Vec<RoleId>,
    forms: Box<[SearchForm]>,
}

#[derive(Clone)]
pub(crate) struct SearchForm {
    pub(crate) lower: String,
    folded: Option<Box<str>>,
}

impl SearchForm {
    pub(crate) fn new(value: &str) -> Self {
        let lower = value.to_lowercase();
        let folded = (!lower.is_ascii())
            .then(|| strip_diacritics(&lower))
            .filter(|value| *value != lower)
            .map(String::into_boxed_str);
        Self { lower, folded }
    }

    fn stripped(&self) -> &str {
        self.folded.as_deref().unwrap_or(&self.lower)
    }

    pub(crate) fn contains(&self, query: &SearchForm) -> bool {
        self.lower.contains(&query.lower)
            || ((self.folded.is_some() || query.folded.is_some())
                && self.stripped().contains(query.stripped()))
    }

    fn score(&self, query: &SearchForm) -> u8 {
        let needs_stripped = self.folded.is_some() || query.folded.is_some();
        if self.lower.starts_with(&query.lower)
            || (needs_stripped && self.stripped().starts_with(query.stripped()))
        {
            return SCORE_EXACT_PREFIX;
        }
        if self.lower.contains(&query.lower)
            || (needs_stripped && self.stripped().contains(query.stripped()))
        {
            return SCORE_CONTAINS;
        }
        if fuzzy_match(&query.lower, &self.lower)
            || (needs_stripped && fuzzy_match(query.stripped(), self.stripped()))
        {
            return SCORE_FUZZY;
        }
        0
    }
}

impl EventEmitter<GuildDirectoryUpdated> for MemberDirectory {}
impl EventEmitter<MemberRolesUpdated> for MemberDirectory {}

impl MemberDirectory {
    pub fn new(media: Media) -> Self {
        Self {
            media,
            guilds: HashMap::new(),
        }
    }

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
        let entry = self.guilds.entry(*guild_id).or_default();
        let mut changes = Changes::default();
        if owner_id.is_some() && entry.owner_id != owner_id {
            entry.owner_id = owner_id;
            changes = Changes {
                any: true,
                roles: true,
            };
        }
        for member in &members {
            changes |= upsert_member(entry, member, false);
        }
        for state in voice_states {
            if let Some(member) = &state.member {
                changes |= upsert_member(entry, member, true);
            }
        }
        announce(*guild_id, changes, cx);
    }

    pub fn ingest_member_list(&mut self, update: &MemberListUpdate, cx: &mut Context<Self>) {
        let entry = self.guilds.entry(update.guild_id).or_default();
        let mut changes = Changes::default();
        for member in update.members() {
            changes |= upsert_member(entry, member, false);
        }
        announce(update.guild_id, changes, cx);
    }

    pub fn ingest_members(
        &mut self,
        guild_id: &GuildId,
        members: &[GuildMember],
        cx: &mut Context<Self>,
    ) {
        if members.is_empty() {
            return;
        }
        let entry = self.guilds.entry(*guild_id).or_default();
        let mut changes = Changes::default();
        for member in members {
            changes |= upsert_member(entry, member, false);
        }
        announce(*guild_id, changes, cx);
    }

    pub fn ingest_voice_state(&mut self, state: &VoiceState, cx: &mut Context<Self>) {
        if let (Some(guild_id), Some(member)) = (&state.guild_id, &state.member) {
            self.ingest_member(guild_id, member, cx);
        }
    }

    pub fn ingest_member(
        &mut self,
        guild_id: &GuildId,
        member: &GuildMember,
        cx: &mut Context<Self>,
    ) {
        let entry = self.guilds.entry(*guild_id).or_default();
        let changes = upsert_member(entry, member, true);
        announce(*guild_id, changes, cx);
    }

    pub fn owner_id(&self, guild_id: &GuildId) -> Option<&UserId> {
        self.guilds
            .get(guild_id)
            .and_then(|guild| guild.owner_id.as_ref())
    }

    pub fn member_roles(&self, guild_id: &GuildId, user_id: &UserId) -> Option<&[RoleId]> {
        self.guilds
            .get(guild_id)
            .and_then(|guild| guild.members.get(user_id))
            .map(|member| member.roles.as_slice())
    }

    pub fn resolve(&self, guild_id: &GuildId, user_id: &UserId) -> Option<MentionTarget> {
        self.guilds
            .get(guild_id)
            .and_then(|guild| guild.members.get(user_id))
            .map(|member| member.to_target(user_id, &self.media))
    }

    pub fn fallback_members(&self, guild_id: &GuildId, limit: usize) -> Vec<MentionTarget> {
        self.ranked(guild_id, None, &[], limit)
    }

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
        self.ranked(
            guild_id,
            Some(SearchForm::new(trimmed)),
            extra_speakers,
            limit,
        )
    }

    fn ranked(
        &self,
        guild_id: &GuildId,
        needle: Option<SearchForm>,
        extra_speakers: &[MentionTarget],
        limit: usize,
    ) -> Vec<MentionTarget> {
        let guild = self.guilds.get(guild_id);
        let mut hits = Vec::new();
        if let Some(guild) = guild {
            for (id, member) in &guild.members {
                let score = needle.as_ref().map_or(SCORE_EXACT_PREFIX, |query| {
                    member
                        .forms
                        .iter()
                        .map(|form| form.score(query))
                        .max()
                        .unwrap_or(0)
                });
                keep_hit(&mut hits, limit, score, member.sort_key(), || {
                    member.to_target(id, &self.media)
                });
            }
        }

        let mut seen = HashSet::new();
        for speaker in extra_speakers {
            let MentionTarget::User {
                id, name, username, ..
            } = speaker
            else {
                continue;
            };
            if guild.is_some_and(|guild| guild.members.contains_key(id)) || !seen.insert(id) {
                continue;
            }
            let name_form = SearchForm::new(name);
            let best = needle.as_ref().map_or(SCORE_EXACT_PREFIX, |query| {
                let mut score = name_form.score(query);
                if !username.is_empty() && username.as_ref() != name.as_ref() {
                    score = score.max(SearchForm::new(username).score(query));
                }
                score
            });
            keep_hit(&mut hits, limit, best, name_form.stripped(), || {
                speaker.clone()
            });
        }

        hits.into_iter().map(|(_, _, target)| target).collect()
    }
}

fn announce(guild: GuildId, changes: Changes, cx: &mut Context<MemberDirectory>) {
    if changes.any {
        cx.emit(GuildDirectoryUpdated(guild));
    }
    if changes.roles {
        cx.emit(MemberRolesUpdated(guild));
    }
}

fn keep_hit(
    hits: &mut Vec<(u8, String, MentionTarget)>,
    limit: usize,
    score: u8,
    name: &str,
    target: impl FnOnce() -> MentionTarget,
) {
    if score == 0 {
        return;
    }
    let index = hits.partition_point(|(other, key, _)| {
        *other > score || (*other == score && key.as_str() <= name)
    });
    if index < limit {
        if hits.len() == limit {
            hits.pop();
        }
        hits.insert(index, (score, name.to_owned(), target()));
    }
}

impl CachedMember {
    fn display_name(&self) -> &str {
        self.nick
            .as_deref()
            .or(self.global_name.as_deref())
            .unwrap_or(&self.username)
    }

    fn sort_key(&self) -> &str {
        if self.display_name().is_empty() {
            return "";
        }
        self.forms.first().map_or("", SearchForm::stripped)
    }

    fn to_target(&self, id: &UserId, media: &Media) -> MentionTarget {
        MentionTarget::User {
            id: *id,
            name: self.display_name().to_owned().into(),
            username: self.username.to_string().into(),
            avatar: self
                .avatar_hash
                .as_deref()
                .map(|hash| crate::widgets::avatar_source(media.avatar_for(id, hash))),
            presence: self.presence,
        }
    }
}

fn build_search_forms(
    nick: Option<&str>,
    global_name: Option<&str>,
    username: &str,
) -> Box<[SearchForm]> {
    let mut forms = Vec::with_capacity(3);
    for value in [nick, global_name, Some(username)]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
    {
        let form = SearchForm::new(value);
        if !forms
            .iter()
            .any(|existing: &SearchForm| existing.lower == form.lower)
        {
            forms.push(form);
        }
    }
    forms.into_boxed_slice()
}

fn upsert_member(
    guild: &mut GuildDirectory,
    member: &GuildMember,
    preserve_presence_if_missing: bool,
) -> Changes {
    let nick = member.nick.as_deref().filter(|s| !s.is_empty());
    let global_name = member.user.global_name.as_deref();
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
            return Changes::default();
        }
        if !names_same {
            existing.nick = nick.map(Into::into);
            existing.global_name = global_name.map(Into::into);
            existing.username = username.into();
            existing.forms = build_search_forms(nick, global_name, username);
        }
        if !avatar_same {
            existing.avatar_hash = avatar_hash.map(Into::into);
        }
        if !presence_same {
            existing.presence = presence;
        }
        if !roles_same {
            existing.roles.clone_from(&member.roles);
        }
        return Changes {
            any: true,
            roles: !roles_same,
        };
    }

    let presence = if preserve_presence_if_missing && member.presence.is_none() {
        Presence::Offline
    } else {
        Presence::of(member)
    };
    let cached = CachedMember {
        nick: nick.map(Into::into),
        global_name: global_name.map(Into::into),
        username: username.into(),
        avatar_hash: avatar_hash.map(Into::into),
        presence,
        roles: member.roles.clone(),
        forms: build_search_forms(nick, global_name, username),
    };
    guild.members.insert(member.user.id, cached);
    Changes {
        any: true,
        roles: !member.roles.is_empty(),
    }
}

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
    #[cfg(target_os = "linux")]
    #[ignore = "memory benchmark, run alone with --ignored --nocapture"]
    fn member_directory_memory() {
        fn anonymous_kib() -> usize {
            std::fs::read_to_string("/proc/self/status")
                .unwrap()
                .lines()
                .find_map(|line| line.strip_prefix("RssAnon:"))
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .parse()
                .unwrap()
        }
        let mut dir = MemberDirectory::new(Media::new("https://media.test/").unwrap());
        let guild = GuildId::new(1);
        let mut user = member("1", "test", None, None);
        let start = anonymous_kib();
        let entry = dir.guilds.entry(guild).or_default();
        for i in 0..50_000 {
            user.user.id = UserId::new(100_000_000_000_000_000 + i);
            user.user.username = format!("member{i}");
            user.user.global_name = (i % 2 == 0).then(|| format!("Member {i}"));
            user.user.avatar = (i % 3 != 0).then(|| format!("{i:032x}"));
            upsert_member(entry, &user, false);
        }
        let cached = anonymous_kib();
        assert_eq!(dir.search(&guild, "mem", &[], 10).len(), 10);
        let searched = anonymous_kib();
        println!(
            "BENCH {{\"members\":50000,\"cached_kib\":{},\"after_search_kib\":{}}}",
            cached.saturating_sub(start),
            searched.saturating_sub(start)
        );
    }

    #[test]
    fn fuzzy_search_finds_subsequence_and_ranks_like_fluxer() {
        let mut dir = MemberDirectory::new(Media::new("https://media.test/").unwrap());
        let guild = GuildId::new(1);
        let entry = dir.guilds.entry(guild).or_default();
        for m in [
            member("1", "Jerry", Some("Jerry"), Some("mandarina zurrandosela")),
            member("2", "mario", None, None),
            member("3", "calamardo", None, None),
            member("4", "ame", None, None),
        ] {
            upsert_member(entry, &m, false);
        }

        let hits = dir.search(&guild, "mar", &[], 10);
        let names: Vec<&str> = hits.iter().map(MentionTarget::name).collect();
        assert_eq!(names, ["mario", "calamardo", "mandarina zurrandosela"]);
    }

    #[test]
    fn suggestions_keep_the_best_matches_and_follow_member_edits() {
        let mut dir = MemberDirectory::new(Media::new("https://media.test/").unwrap());
        let guild = GuildId::new(1);
        let entry = dir.guilds.entry(guild).or_default();
        let mut alice = member("1", "ali", Some("Alice"), Some("Zebra"));
        alice.user.avatar = Some("a_123".into());
        for m in [
            &alice,
            &member("2", "bob", Some("BóB"), None),
            &member("3", "bobby", None, None),
        ] {
            assert!(upsert_member(entry, m, false).any);
        }
        assert!(!upsert_member(entry, &alice, false).any);
        assert_eq!(dir.fallback_members(&guild, 1)[0].name(), "BóB");
        assert_eq!(dir.search(&guild, "b", &[], 1)[0].name(), "BóB");
        let extra = MentionTarget::member(&member("4", "barry", None, None), &dir.media);
        assert_eq!(dir.search(&guild, "b", &[extra], 1)[0].name(), "barry");
        assert!(dir.search(&guild, "ali", &[], 1)[0] == MentionTarget::member(&alice, &dir.media));

        alice.nick = None;
        alice.user.avatar = None;
        assert!(upsert_member(dir.guilds.get_mut(&guild).unwrap(), &alice, false).any);
        assert_eq!(dir.fallback_members(&guild, 1)[0].name(), "Alice");
        assert!(
            dir.resolve(&guild, &alice.user.id).unwrap()
                == MentionTarget::member(&alice, &dir.media)
        );
        assert!(dir.search(&guild, "zebra", &[], 1).is_empty());
    }

    #[test]
    fn matches_diacritics_and_extra_speakers_without_duplicates() {
        let mut dir = MemberDirectory::new(Media::new("https://media.test/").unwrap());
        let guild = GuildId::new(1);
        let entry = dir.guilds.entry(guild).or_default();
        upsert_member(entry, &member("1", "jose", Some("José"), None), false);

        let extra = [
            MentionTarget::User {
                id: UserId::new(1),
                name: "José".into(),
                username: "jose".into(),
                avatar: None,
                presence: Presence::Offline,
            },
            MentionTarget::User {
                id: UserId::new(2),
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
