//! Frames lemon sends: focus, member lists, member search and voice state.

use serde_json::{Value, json};

use fluxer_model::{ChannelId, GuildId, MemberRange, StreamKey};

use super::VoiceJoin;
use super::connection::Voice;

const MEMBER_SEARCH_LIMIT: usize = 25;

pub(super) fn focus(guild: &GuildId) -> Value {
    json!({"op": 14, "d": {"subscriptions": {(guild.to_string()): {"active": true}}}})
}

pub(super) fn member_list_subscription(
    guild: &GuildId,
    members: Option<&(ChannelId, Vec<MemberRange>)>,
    previous: Option<&(GuildId, ChannelId)>,
) -> Value {
    let mut subscriptions = json!({});
    if let Some((channel, ranges)) = members {
        subscriptions[guild.to_string()]["member_list_channels"][channel.to_string()] =
            json!(ranges);
    }
    // Fluxer merges this map. An empty range explicitly clears the old channel.
    if let Some((previous_guild, previous_channel)) = previous
        && (previous_guild != guild
            || members.is_none_or(|(channel, _)| channel != previous_channel))
    {
        subscriptions[previous_guild.to_string()]["member_list_channels"]
            [previous_channel.to_string()] = json!([]);
    }
    json!({"op": 14, "d": {"subscriptions": subscriptions}})
}

pub(super) fn request_members(guild: &GuildId, query: &str, nonce: &str) -> Value {
    json!({"op": 8, "d": {
        "guild_id": guild, "query": query, "limit": MEMBER_SEARCH_LIMIT,
        "presences": true, "nonce": nonce,
    }})
}

/// lemon talks, mutes, watches and streams its screen, but publishes no camera.
pub(super) fn voice_state(voice: &Voice) -> Value {
    let VoiceJoin {
        guild,
        channel,
        flags,
        ..
    } = &voice.join;
    let watching = flags
        .watching
        .as_ref()
        .map(|connection_id| StreamKey::new(guild, channel, connection_id));
    json!({"op": 4, "d": {
        "guild_id": guild,
        "channel_id": channel,
        "connection_id": voice.connection_id,
        "self_mute": flags.self_mute,
        "self_deaf": flags.self_deaf,
        "self_video": false,
        "self_stream": flags.streaming,
        "viewer_stream_keys": watching.as_ref().map(StreamKey::as_str).as_slice(),
    }})
}

/// Before the server assigns a connection id, a null guild and channel end
/// every voice connection of this session, and lemon opens only one.
pub(super) fn leave(voice: &Voice) -> Value {
    let guild = voice.connection_id.as_ref().map(|_| voice.join.guild);
    json!({"op": 4, "d": {
        "guild_id": guild,
        "channel_id": null,
        "connection_id": voice.connection_id,
        "self_mute": true,
        "self_deaf": true,
        "self_video": false,
        "self_stream": false,
        "viewer_stream_keys": [],
    }})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::connection::tests::voice;

    #[test]
    fn switching_channels_and_hiding_unsubscribe_the_previous_channel() {
        let guild: GuildId = serde_json::from_value(json!("1")).unwrap();
        let channel = |id| serde_json::from_value::<ChannelId>(json!(id)).unwrap();
        let second = (channel("3"), vec![[0, 99]]);
        assert_eq!(
            member_list_subscription(&guild, Some(&second), Some(&(guild, channel("2")))),
            json!({"op": 14, "d": {"subscriptions": {"1": {
                "member_list_channels": {"2": [], "3": [[0, 99]]}
            }}}})
        );
        assert_eq!(
            member_list_subscription(&guild, None, Some(&(guild, second.0))),
            json!({"op": 14, "d": {"subscriptions": {"1": {
                "member_list_channels": {"3": []}
            }}}})
        );
    }

    #[test]
    fn member_search_asks_by_prefix_for_presences_with_a_nonce() {
        let guild: GuildId = serde_json::from_value(json!("1")).unwrap();
        assert_eq!(
            request_members(&guild, "am", "m3"),
            json!({"op": 8, "d": {
                "guild_id": "1", "query": "am", "limit": 25, "presences": true, "nonce": "m3",
            }})
        );
    }

    #[test]
    fn joining_publishes_only_the_mic() {
        let payload = voice_state(&voice(None, None));
        assert_eq!(
            payload,
            json!({"op": 4, "d": {
                "guild_id": "1", "channel_id": "2", "connection_id": null,
                "self_mute": false, "self_deaf": false, "self_video": false,
                "self_stream": false, "viewer_stream_keys": [],
            }})
        );
    }

    #[test]
    fn watching_names_the_stream_key() {
        let payload = voice_state(&voice(Some("me"), Some("them")));
        assert_eq!(payload["d"]["connection_id"], "me");
        assert_eq!(payload["d"]["viewer_stream_keys"], json!(["1:2:them"]));
    }

    #[test]
    fn streaming_sets_self_stream() {
        let mut streaming = voice(Some("me"), None);
        streaming.join.flags.streaming = true;
        assert_eq!(voice_state(&streaming)["d"]["self_stream"], true);
    }

    #[test]
    fn leaving_targets_the_connection_once_known() {
        let known = leave(&voice(Some("me"), Some("them")));
        assert_eq!(known["d"]["guild_id"], "1");
        assert_eq!(known["d"]["channel_id"], Value::Null);
        assert_eq!(known["d"]["connection_id"], "me");
        assert_eq!(known["d"]["viewer_stream_keys"], json!([]));

        let pending = leave(&voice(None, None));
        assert_eq!(pending["d"]["guild_id"], Value::Null);
        assert_eq!(pending["d"]["connection_id"], Value::Null);
    }
}
