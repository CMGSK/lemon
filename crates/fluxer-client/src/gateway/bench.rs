use std::hint::black_box;
use std::time::Instant;

use serde_json::json;
use serde_json::value::RawValue;

use super::inbound::{Payload, ReadyPayload};
use fluxer_model::Message;
use lemon_bench::{millis, report};

fn id(kind: u64, a: usize, b: usize) -> String {
    (100_000_000_000_000_000 * kind + 1_000_000 * a as u64 + b as u64).to_string()
}

const READY_GUILDS: usize = 30;
const READY_EMOJIS: usize = 40;
const READY_VOICE_STATES: usize = 2;

fn make_ready_json() -> String {
    let mut guilds = Vec::new();
    for g in 0..READY_GUILDS {
        let channels: Vec<_> = (0..50usize)
            .map(|c| {
                json!({
                    "id": id(1, g, c),
                    "type": 0,
                    "name": format!("channel-{c}"),
                    "topic": "A realistic channel topic with metadata that READY always includes",
                    "position": c,
                    "permission_overwrites": [
                        {"id": "100", "type": 0, "allow": "1024", "deny": "0"},
                        {"id": "101", "type": 0, "allow": "2048", "deny": "0"}
                    ]
                })
            })
            .collect();
        let emojis: Vec<_> = (0..READY_EMOJIS)
            .map(|e| {
                json!({
                    "id": id(2, g, e),
                    "name": format!("custom_emoji_{e}"),
                    "animated": e.is_multiple_of(5),
                    "available": true
                })
            })
            .collect();
        let voice_states: Vec<_> = (0..READY_VOICE_STATES)
            .map(|v| {
                json!({
                    "guild_id": id(3, g, 0),
                    "channel_id": id(4, g, v),
                    "connection_id": format!("conn_{g}_{v}"),
                    "self_mute": false,
                    "self_deaf": false,
                    "mute": false,
                    "deaf": false,
                    "member": { "user": { "id": id(5, g, v), "username": format!("user_{v}") } }
                })
            })
            .collect();
        guilds.push(json!({
            "id": id(3, g, 0),
            "properties": { "name": format!("Guild {g}"), "features": ["ANIMATED_ICON"] },
            "channels": channels,
            "emojis": emojis,
            "voice_states": voice_states,
        }));
    }
    let presences: Vec<_> = (0..200usize)
        .map(|p| {
            json!({
                "user": { "id": id(6, p, 0) },
                "status": "online",
                "activities": [{ "name": "Playing Game", "type": 0, "state": "In match" }]
            })
        })
        .collect();
    json!({
        "op": 0,
        "s": 1,
        "t": "READY",
        "d": {
            "session_id": "sess_bench_1234567890",
            "user": { "id": id(7, 0, 0), "username": "bench", "traits": ["nitro"] },
            "guilds": guilds,
            "presences": presences,
        }
    })
    .to_string()
}

fn make_presence_json() -> String {
    json!({
        "op": 0,
        "s": 42,
        "t": "PRESENCE_UPDATE",
        "d": {
            "user": { "id": "123456789012345678", "username": "someone" },
            "guild_id": "987654321098765432",
            "status": "idle",
            "client_status": { "desktop": "idle" },
            "activities": [{
                "name": "Visual Studio Code",
                "type": 0,
                "details": "Editing gateway.rs",
                "state": "Workspace: lemon",
                "timestamps": { "start": 1700000000000i64 },
                "assets": { "large_image": "rust", "large_text": "Rust" }
            }]
        }
    })
    .to_string()
}

fn make_message_json() -> String {
    json!({
        "op": 0,
        "s": 99,
        "t": "MESSAGE_CREATE",
        "d": {
            "id": "555555555555555555",
            "channel_id": "444444444444444444",
            "type": 0,
            "content": "Hey <@123456789>, check out https://example.com/perf!",
            "timestamp": "2026-01-01T12:00:00.000Z",
            "author": { "id": "111111111111111111", "username": "alice", "global_name": "Alice" },
            "mentions": [{ "id": "123456789", "username": "bob" }],
            "attachments": [],
            "embeds": []
        }
    })
    .to_string()
}

#[test]
#[ignore = "benchmark"]
fn gateway_benchmark() {
    let ready_text = make_ready_json();
    let presence_text = make_presence_json();
    let message_text = make_message_json();

    let t_ready = Instant::now();
    for _ in 0..10 {
        let payload: Payload<'_> = serde_json::from_str(&ready_text).unwrap();
        let raw_d = payload.d.map_or("null", RawValue::get);
        let ready: ReadyPayload = serde_json::from_str(raw_d).unwrap();
        black_box(ready.guilds.len());
    }
    let ready_10_ms = millis(t_ready);

    let t_ign = Instant::now();
    for _ in 0..10_000 {
        let payload: Payload<'_> = serde_json::from_str(&presence_text).unwrap();
        black_box((payload.op, payload.t, payload.s));
    }
    let ignored_10k_ms = millis(t_ign);

    let t_msg = Instant::now();
    for _ in 0..5_000 {
        let payload: Payload<'_> = serde_json::from_str(&message_text).unwrap();
        let raw_d = payload.d.map_or("null", RawValue::get);
        let msg: Message = serde_json::from_str(raw_d).unwrap();
        black_box(msg.id);
    }
    let messages_5k_ms = millis(t_msg);

    report(json!({

        "ready_10_ms": ready_10_ms,

        "ignored_10k_ms": ignored_10k_ms,

        "messages_5k_ms": messages_5k_ms,

    }));
}
