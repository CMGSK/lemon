use std::collections::HashMap;

use fluxer_model::{Channel, ChannelId, MessageId, UserId};
use lemon_state::DirectMessages;
use proptest::prelude::*;
use serde_json::json;

const DIRECT: u8 = 1;
const TEXT: u8 = 0;

/// A conversation with user `id + 100`, whose last message is `last`.
fn dm(id: u64, last: Option<u64>) -> Channel {
    channel(id, DIRECT, last)
}

fn channel(id: u64, kind: u8, last: Option<u64>) -> Channel {
    let user = id + 100;
    serde_json::from_value(json!({
        "id": id.to_string(),
        "type": kind,
        "name": null,
        "parent_id": null,
        "recipients": [{"id": user.to_string(), "username": format!("user{user}")}],
        "last_message_id": last.map(|last| last.to_string()),
    }))
    .expect("channel")
}

fn channel_id(id: u64) -> ChannelId {
    serde_json::from_value(json!(id.to_string())).expect("channel id")
}

fn message_id(id: u64) -> MessageId {
    serde_json::from_value(json!(id.to_string())).expect("message id")
}

fn user(id: u64) -> UserId {
    serde_json::from_value(json!(id.to_string())).expect("user id")
}

fn order(list: &DirectMessages) -> Vec<u64> {
    list.recent()
        .iter()
        .map(|channel| channel.id.get())
        .collect()
}

fn last(list: &DirectMessages, id: u64) -> Option<u64> {
    list.recent()
        .iter()
        .find(|channel| channel.id.get() == id)
        .and_then(|channel| channel.last_message_id)
        .map(MessageId::get)
}

#[test]
fn the_most_recently_active_conversation_comes_first() {
    let mut list = DirectMessages::default();
    list.replace([dm(1, Some(50)), dm(2, Some(70)), dm(3, None), dm(60, None)]);
    // A conversation with no messages counts from when it opened.
    assert_eq!(order(&list), [2, 60, 1, 3]);
}

#[test]
fn equally_recent_conversations_keep_a_stable_order() {
    let mut list = DirectMessages::default();
    list.replace([dm(9, Some(50)), dm(4, Some(50)), dm(7, Some(50))]);
    assert_eq!(order(&list), [4, 7, 9]);
}

#[test]
fn only_direct_messages_are_listed() {
    let mut list = DirectMessages::default();
    list.replace([dm(1, None), channel(2, TEXT, None)]);
    assert!(!list.upsert(channel(3, TEXT, None)));
    assert_eq!(order(&list), [1]);
}

#[test]
fn a_new_message_moves_its_conversation_up() {
    let mut list = DirectMessages::default();
    list.replace([dm(1, Some(50)), dm(2, Some(70))]);
    assert!(list.message(&channel_id(1), message_id(80)));
    assert_eq!(order(&list), [1, 2]);
}

#[test]
fn an_older_message_or_an_unknown_channel_moves_nothing() {
    let mut list = DirectMessages::default();
    list.replace([dm(1, Some(50))]);
    assert!(!list.message(&channel_id(1), message_id(40)));
    assert!(!list.message(&channel_id(5), message_id(90)));
    assert_eq!(last(&list, 1), Some(50));
    assert!(!list.contains(&channel_id(5)));
}

#[test]
fn an_update_with_a_stale_last_message_keeps_the_newer_one() {
    let mut list = DirectMessages::default();
    list.replace([dm(1, Some(50))]);
    assert!(list.message(&channel_id(1), message_id(80)));
    assert!(list.upsert(dm(1, Some(60))));
    assert_eq!(last(&list, 1), Some(80));
    assert!(list.upsert(dm(1, Some(90))));
    assert_eq!(last(&list, 1), Some(90));
}

#[test]
fn removing_a_conversation_reports_whether_it_was_listed() {
    let mut list = DirectMessages::default();
    list.replace([dm(1, None)]);
    assert!(list.remove(&channel_id(1)));
    assert!(!list.remove(&channel_id(1)));
    assert!(list.is_empty());
}

#[test]
fn a_conversation_is_found_by_the_person_in_it() {
    let mut list = DirectMessages::default();
    list.replace([dm(1, None), dm(2, None)]);
    assert_eq!(
        list.with(&user(102)).map(|channel| channel.id.get()),
        Some(2)
    );
    assert!(list.with(&user(103)).is_none());
}

#[derive(Clone, Debug)]
enum Event {
    Upsert { channel: u64, last: Option<u64> },
    Message { channel: u64, id: u64 },
}

fn event() -> impl Strategy<Value = Event> {
    prop_oneof![
        (1..6u64, proptest::option::of(10..100u64))
            .prop_map(|(channel, last)| Event::Upsert { channel, last }),
        (1..6u64, 10..100u64).prop_map(|(channel, id)| Event::Message { channel, id }),
    ]
}

proptest! {
    /// However channel updates and messages interleave, each conversation
    /// shows the newest message any of them named.
    #[test]
    fn activity_only_moves_forward(events in proptest::collection::vec(event(), 0..40)) {
        let mut list = DirectMessages::default();
        let mut newest: HashMap<u64, Option<u64>> = HashMap::new();
        for event in events {
            match event {
                Event::Upsert { channel, last } => {
                    list.upsert(dm(channel, last));
                    let seen = newest.entry(channel).or_default();
                    *seen = (*seen).max(last);
                }
                Event::Message { channel, id } => {
                    list.message(&channel_id(channel), message_id(id));
                    // Message ids sit above every channel id here, so a
                    // message always beats a conversation with none.
                    if let Some(seen) = newest.get_mut(&channel)
                        && seen.is_none_or(|seen| id > seen)
                    {
                        *seen = Some(id);
                    }
                }
            }
        }
        for (channel, seen) in newest {
            prop_assert_eq!(last(&list, channel), seen);
        }
    }
}
