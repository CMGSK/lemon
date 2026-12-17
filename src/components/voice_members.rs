use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use gpui_kit::*;

use crate::api::{ChannelId, GuildId, Media, VoiceState};
use crate::components::chat::Author;
use crate::voice::VoiceCall;

/// Who is in which voice channel. Keyed by voice connection, since one user
/// can connect more than once, and indexed by channel so per-channel lookups
/// are O(1) slice borrows instead of scanning every guild.
#[derive(Default)]
pub struct VoiceMembers {
    local_author: Option<Author>,
    connections: HashMap<String, Connected>,
    /// Pre-sorted by `(author.name, connection_id)` for each channel.
    by_channel: HashMap<ChannelId, Vec<VoiceMember>>,
}

struct Connected {
    guild: Option<GuildId>,
    channel: ChannelId,
    author: Author,
}

/// Someone connected to a voice channel.
#[derive(Clone)]
pub struct VoiceMember {
    pub connection_id: SharedString,
    pub author: Author,
    pub muted: bool,
    pub deafened: bool,
}

/// Emitted whenever voice channel membership changes so views can ignore
/// unrelated guilds or channels without re-rendering.
pub struct VoiceMembersChanged {
    pub guild: Option<GuildId>,
    /// `None` means guild-wide (e.g. `replace_guild`); `Some` lists the
    /// affected channel(s) for a single `VoiceState` update.
    pub channels: Option<Vec<ChannelId>>,
}

impl VoiceMembersChanged {
    pub fn affects_guild(&self, guild: &GuildId) -> bool {
        self.guild.as_ref().is_none_or(|changed| changed == guild)
    }

    pub fn affects_channel(&self, channel: &ChannelId) -> bool {
        self.channels
            .as_ref()
            .is_none_or(|channels| channels.contains(channel))
    }
}

impl EventEmitter<VoiceMembersChanged> for VoiceMembers {}

impl VoiceMembers {
    pub fn new(local_author: Author) -> Self {
        Self {
            local_author: Some(local_author),
            ..Self::default()
        }
    }

    pub fn replace_guild(
        &mut self,
        guild: &GuildId,
        states: Vec<VoiceState>,
        media: &Media,
        cx: &mut Context<Self>,
    ) {
        let mut touched = HashSet::new();
        self.connections.retain(|conn_id, connected| {
            if connected.guild.as_ref() == Some(guild) {
                if let Some(list) = self.by_channel.get_mut(&connected.channel) {
                    list.retain(|member| member.connection_id.as_ref() != conn_id);
                    touched.insert(connected.channel.clone());
                }
                false
            } else {
                true
            }
        });
        for state in states {
            if let Some((_, ch_a, ch_b)) = self.update_connection(state, media, false) {
                if let Some(ch) = ch_a {
                    touched.insert(ch);
                }
                if let Some(ch) = ch_b {
                    touched.insert(ch);
                }
            }
        }
        for channel in touched {
            match self.by_channel.get_mut(&channel) {
                Some(list) if list.is_empty() => {
                    self.by_channel.remove(&channel);
                }
                Some(list) => sort_members(list),
                None => {}
            }
        }
        cx.emit(VoiceMembersChanged {
            guild: Some(guild.clone()),
            channels: None,
        });
    }

    pub fn apply(&mut self, state: VoiceState, media: &Media, cx: &mut Context<Self>) {
        if let Some((guild, ch_a, ch_b)) = self.update_connection(state, media, true) {
            let mut channels = Vec::with_capacity(2);
            if let Some(ch) = ch_a {
                channels.push(ch);
            }
            if let Some(ch) = ch_b
                && !channels.contains(&ch)
            {
                channels.push(ch);
            }
            cx.emit(VoiceMembersChanged {
                guild,
                channels: Some(channels),
            });
        }
    }

    /// Returns `Some((guild, old_channel, new_channel))` when the membership map
    /// actually changed.
    fn update_connection(
        &mut self,
        state: VoiceState,
        media: &Media,
        maintain_order: bool,
    ) -> Option<(Option<GuildId>, Option<ChannelId>, Option<ChannelId>)> {
        let connection_id = state.connection_id?;
        let known = self.connections.remove(&connection_id);
        let old_guild = known.as_ref().and_then(|c| c.guild.clone());
        let old_channel = known.as_ref().map(|c| c.channel.clone());

        if let Some(old_ch) = &old_channel
            && let Some(list) = self.by_channel.get_mut(old_ch)
        {
            list.retain(|member| member.connection_id.as_ref() != connection_id);
            if maintain_order && list.is_empty() {
                self.by_channel.remove(old_ch);
            }
        }

        let Some(channel) = state.channel_id else {
            return known.map(|_| (state.guild_id.or(old_guild), old_channel, None));
        };
        let author = match (state.member, known) {
            (Some(member), _) => Author::new(&member.user, media),
            (None, Some(known)) => known.author,
            (None, None) => {
                let user_id = state.user_id.as_ref()?;
                let author = self
                    .local_author
                    .as_ref()
                    .filter(|author| &author.id == user_id);
                author
                    .or_else(|| {
                        self.connections
                            .values()
                            .map(|connection| &connection.author)
                            .find(|author| &author.id == user_id)
                    })?
                    .clone()
            }
        };
        let guild = state.guild_id.or(old_guild);
        let member = VoiceMember {
            connection_id: connection_id.clone().into(),
            author: author.clone(),
            muted: state.guild_mute || state.self_mute,
            deafened: state.guild_deaf || state.self_deaf,
        };
        let list = self.by_channel.entry(channel.clone()).or_default();
        if maintain_order {
            let pos = list
                .binary_search_by(|existing| member_key(existing).cmp(&member_key(&member)))
                .unwrap_or_else(|pos| pos);
            list.insert(pos, member);
        } else {
            list.push(member);
        }
        self.connections.insert(
            connection_id,
            Connected {
                guild: guild.clone(),
                channel: channel.clone(),
                author,
            },
        );
        Some((guild, old_channel, Some(channel)))
    }

    /// Whoever is in the channel, sorted by `(author.name, connection_id)`.
    /// O(1) slice borrow with zero allocations.
    pub fn in_channel(&self, channel: &ChannelId) -> &[VoiceMember] {
        self.by_channel
            .get(channel)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn in_call(&self, call: &VoiceCall) -> Cow<'_, [VoiceMember]> {
        self.with_local_connection(
            call.channel_id(),
            call.connected_connection_id(),
            call.muted(),
            call.deafened(),
        )
    }

    fn with_local_connection(
        &self,
        channel: &ChannelId,
        connection: Option<&str>,
        muted: bool,
        deafened: bool,
    ) -> Cow<'_, [VoiceMember]> {
        let members = self.in_channel(channel);
        let (Some(connection), Some(author)) = (connection, &self.local_author) else {
            return Cow::Borrowed(members);
        };
        if members
            .iter()
            .any(|member| member.connection_id.as_ref() == connection)
        {
            return Cow::Borrowed(members);
        }
        let mut members = members.to_vec();
        members.push(VoiceMember {
            connection_id: connection.to_owned().into(),
            author: author.clone(),
            muted,
            deafened,
        });
        sort_members(&mut members);
        Cow::Owned(members)
    }

    pub fn member_name(&self, channel: &ChannelId, connection_id: &str) -> Option<SharedString> {
        self.in_channel(channel)
            .iter()
            .find(|member| member.connection_id.as_ref() == connection_id)
            .map(|member| member.author.name.clone())
    }
}

#[inline]
fn member_key(member: &VoiceMember) -> (&str, &str) {
    (member.author.name.as_ref(), member.connection_id.as_ref())
}

fn sort_members(list: &mut [VoiceMember]) {
    list.sort_by(|a, b| member_key(a).cmp(&member_key(b)));
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn media() -> Media {
        Media::new("https://media.example.test")
    }

    fn channel_id(id: &str) -> ChannelId {
        serde_json::from_value(json!(id)).unwrap()
    }

    fn state(guild: &str, channel: Option<&str>, conn: &str, name: &str) -> VoiceState {
        serde_json::from_value(json!({
            "guild_id": guild,
            "channel_id": channel,
            "connection_id": conn,
            "self_mute": false,
            "self_deaf": false,
            "mute": false,
            "deaf": false,
            "member": {
                "user": {
                    "id": format!("u_{conn}"),
                    "username": name,
                }
            }
        }))
        .unwrap()
    }

    #[core::prelude::v1::test]
    fn confirmed_local_connection_fills_missing_roster_entry_until_gateway_update() {
        let media = media();
        let profile = state("g1", Some("vc1"), "other-client", "Blur")
            .member
            .unwrap();
        let mut vm = VoiceMembers::new(Author::new(&profile.user, &media));
        vm.update_connection(
            state("g1", Some("vc1"), "other-client", "Blur"),
            &media,
            true,
        );
        let vc2 = channel_id("vc2");
        assert!(
            vm.with_local_connection(&vc2, None, false, false)
                .is_empty()
        );
        let fallback = vm.with_local_connection(&vc2, Some("lemon"), true, false);
        assert_eq!(fallback[0].connection_id.as_ref(), "lemon");
        assert_eq!(fallback[0].author.name.as_ref(), "Blur");
        assert!(fallback[0].muted);
        drop(fallback);

        vm.update_connection(state("g1", Some("vc2"), "lemon", "Blur"), &media, true);
        let confirmed = vm.with_local_connection(&vc2, Some("lemon"), true, false);
        assert!(matches!(confirmed, Cow::Borrowed(_)));
        assert_eq!(confirmed.len(), 1);
        assert!(!confirmed[0].muted);
        assert_eq!(vm.in_channel(&channel_id("vc1")).len(), 1);
    }

    #[core::prelude::v1::test]
    fn memberless_update_keeps_a_second_connection_in_its_own_channel() {
        let mut vm = VoiceMembers::default();
        let media = media();
        vm.update_connection(
            state("g1", Some("vc1"), "other-client", "Blur"),
            &media,
            true,
        );
        let lemon: VoiceState = serde_json::from_value(json!({
            "guild_id": "g1",
            "channel_id": "vc2",
            "connection_id": "lemon",
            "user_id": "u_other-client",
            "self_mute": true
        }))
        .unwrap();

        assert!(vm.update_connection(lemon, &media, true).is_some());
        let other = &vm.in_channel(&channel_id("vc1"))[0];
        let lemon = &vm.in_channel(&channel_id("vc2"))[0];
        assert_eq!(other.connection_id.as_ref(), "other-client");
        assert_eq!(lemon.connection_id.as_ref(), "lemon");
        assert_eq!(lemon.author.id, other.author.id);
        assert_eq!(lemon.author.name.as_ref(), "Blur");
        assert!(lemon.muted);
    }

    #[core::prelude::v1::test]
    fn in_channel_returns_sorted_slice_and_tracks_moves_and_leaves() {
        let mut vm = VoiceMembers::default();
        let media = media();
        vm.update_connection(state("g1", Some("vc1"), "c2", "Zoe"), &media, true);
        vm.update_connection(state("g1", Some("vc1"), "c1", "Alice"), &media, true);
        vm.update_connection(state("g2", Some("vc2"), "c3", "Bob"), &media, true);

        let vc1 = channel_id("vc1");
        let vc2 = channel_id("vc2");
        let names: Vec<_> = vm
            .in_channel(&vc1)
            .iter()
            .map(|m| m.author.name.as_ref())
            .collect();
        assert_eq!(names, vec!["Alice", "Zoe"]);
        assert_eq!(vm.in_channel(&vc2).len(), 1);

        // Move Zoe from vc1 to vc2
        vm.update_connection(state("g1", Some("vc2"), "c2", "Zoe"), &media, true);
        assert_eq!(vm.in_channel(&vc1).len(), 1);
        let vc2_names: Vec<_> = vm
            .in_channel(&vc2)
            .iter()
            .map(|m| m.author.name.as_ref())
            .collect();
        assert_eq!(vc2_names, vec!["Bob", "Zoe"]);

        // Leave vc1
        vm.update_connection(state("g1", None, "c1", "Alice"), &media, true);
        assert!(vm.in_channel(&vc1).is_empty());
        assert!(!vm.by_channel.contains_key(&vc1));
    }
}
