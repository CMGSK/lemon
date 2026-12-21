//! Characterization of the wire format over sanitized payloads shaped like
//! the ones Fluxer sends.

use fluxer_model::{
    Channel, ChannelId, Guild, GuildId, GuildRole, Message, MessageId, MessageKind,
    OverwriteTarget, Permissions, RoleId, UserId, VoiceState,
};

fn fixture<T: serde::de::DeserializeOwned>(name: &str) -> T {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{path}: {err}"));
    serde_json::from_str(&text).unwrap_or_else(|err| panic!("{path}: {err}"))
}

#[test]
fn a_reply_keeps_its_ids_exact_and_drops_only_the_unreadable_embed() {
    let message: Message = fixture("message_reply.json");
    assert_eq!(message.id, MessageId::new(1_453_912_345_678_901_250));
    assert_eq!(
        message.channel_id,
        ChannelId::new(1_453_900_000_000_000_020)
    );
    assert_eq!(message.kind, MessageKind::Reply);
    assert_eq!(message.author.id, UserId::new(1_453_800_000_000_000_007));
    assert_eq!(message.author.display_name(), "Ari");
    assert_eq!(message.attachments.len(), 1);
    assert_eq!(message.embeds.len(), 1);
    assert_eq!(
        message.mentions[0].id,
        UserId::new(1_453_800_000_000_000_008)
    );
    assert!(message.reactions.is_empty());
    assert_eq!(
        message.message_reference.map(|reply| reply.message_id),
        Some(MessageId::new(1_453_912_345_678_901_240))
    );
    assert!(matches!(message.referenced_message, Some(None)));
}

#[test]
fn guild_permissions_keep_unknown_high_bits_and_odd_values_read_as_none() {
    let guilds: Vec<Guild> = fixture("guilds.json");
    let ids: Vec<_> = guilds.iter().map(|guild| guild.id).collect();
    assert_eq!(
        ids,
        [1, 2, 3].map(|n| GuildId::new(1_453_600_000_000_000_000 + n))
    );
    // 2^53 + 1: a float on the way would round it.
    assert_eq!(
        guilds[0].permissions.map(|bits| bits.bits()),
        Some(9_007_199_254_740_993)
    );
    assert_eq!(
        guilds[0].owner_id,
        Some(UserId::new(1_453_800_000_000_000_007))
    );
    assert_eq!(guilds[1].permissions, None);
    assert_eq!(guilds[2].permissions, None);
}

#[test]
fn overwrites_name_their_target_and_unknown_kinds_are_skipped() {
    let channel: Channel = fixture("channel_overwrites.json");
    assert_eq!(
        channel.parent_id,
        Some(ChannelId::new(1_453_900_000_000_000_010))
    );
    assert_eq!(
        channel.last_message_id,
        Some(MessageId::new(1_453_912_345_678_901_300))
    );
    let targets: Vec<_> = channel
        .permission_overwrites
        .iter()
        .map(|overwrite| overwrite.target)
        .collect();
    assert_eq!(
        targets,
        [
            OverwriteTarget::Role(RoleId::everyone(GuildId::new(1_453_600_000_000_000_001))),
            OverwriteTarget::Role(RoleId::new(1_453_700_000_000_000_003)),
            OverwriteTarget::Member(UserId::new(1_453_800_000_000_000_007)),
        ]
    );
    let member = channel.permission_overwrites[2];
    assert_eq!(member.allow, Permissions::MANAGE_MESSAGES);
    assert_eq!(member.deny, Permissions::empty());
}

#[test]
fn a_voice_state_carries_its_member_and_roles() {
    let state: VoiceState = fixture("voice_state.json");
    assert_eq!(
        state.guild_id,
        Some(GuildId::new(1_453_600_000_000_000_001))
    );
    assert_eq!(
        state.channel_id,
        Some(ChannelId::new(1_453_900_000_000_000_030))
    );
    assert!(state.self_mute && state.self_stream && !state.guild_mute);
    let member = state.member.unwrap();
    assert_eq!(member.user.id, UserId::new(1_453_800_000_000_000_007));
    assert_eq!(
        member.roles,
        [3, 4].map(|n| RoleId::new(1_453_700_000_000_000_000 + n))
    );
}

#[test]
fn a_role_with_unreadable_permissions_keeps_its_place_with_none() {
    let roles: Vec<GuildRole> = fixture("roles.json");
    assert_eq!(roles.len(), 3);
    assert_eq!(roles[1].permissions, Permissions::ADMINISTRATOR);
    assert_eq!(roles[2].name, "odd");
    assert_eq!(roles[2].permissions, Permissions::empty());
}
