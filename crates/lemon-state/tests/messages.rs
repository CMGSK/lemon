//! How a channel's messages reconcile live events, history pages, catch-up
//! pages and this client's own sends, whatever order they arrive in.

use std::collections::{HashMap, HashSet};

use fluxer_model::{Message, MessageId, UserId};
use lemon_state::{Change, Delivery, MessageLog, Nonce};
use proptest::prelude::*;
use serde_json::json;

const ME: u64 = 1;
const THEM: u64 = 2;

/// Each item is the version of the message it shows: 0 as created, then
/// one more for each edit.
type Log = MessageLog<u8>;

fn message(id: u64, author: u64, version: u8, nonce: Option<&str>) -> Message {
    let edited = (version > 0).then(|| format!("2026-01-01T10:00:{version:02}Z"));
    serde_json::from_value(json!({
        "id": id.to_string(), "channel_id": "5", "type": 0,
        "content": version.to_string(), "timestamp": "2026-01-01T10:00:00Z",
        "edited_timestamp": edited, "nonce": nonce,
        "author": {"id": author.to_string(), "username": format!("user{author}")},
    }))
    .expect("message")
}

fn live(id: u64) -> Message {
    message(id, THEM, 0, None)
}

fn edit(id: u64, version: u8) -> Message {
    message(id, THEM, version, None)
}

fn echo(id: u64, nonce: &Nonce) -> Message {
    message(id, ME, 0, Some(nonce.as_str()))
}

fn build(message: Message, _: Option<&mut u8>) -> u8 {
    message.content.parse().expect("version")
}

fn fresh(message: Message) -> u8 {
    build(message, None)
}

fn shows(item: &u8, message: &Message) -> bool {
    *item == build(message.clone(), None)
}

fn id(id: u64) -> MessageId {
    MessageId::new(id)
}

fn user(id: u64) -> UserId {
    serde_json::from_value(json!(id.to_string())).expect("user id")
}

fn send(log: &mut Log, nonce: &str) -> Nonce {
    let nonce = Nonce::new(nonce);
    log.push_pending(user(ME), nonce.clone(), None, 0);
    nonce
}

/// The log top to bottom: sent ids, then `~nonce` for each send.
fn rows(log: &Log) -> Vec<String> {
    log.iter()
        .map(|slot| match &slot.delivery {
            Delivery::Sent(id) => id.get().to_string(),
            Delivery::Sending(nonce) | Delivery::Failed { nonce, .. } => {
                format!("~{}", nonce.as_str())
            }
        })
        .collect()
}

fn with(ids: &[u64]) -> Log {
    let mut log = Log::default();
    log.prepend(ids.iter().copied().map(live).collect(), fresh);
    log
}

#[test]
fn a_message_missed_while_away_lands_in_id_order() {
    let mut log = with(&[10, 30]);

    let page = [live(10), live(20), live(30)];
    log.catch_up(&page, false, shows, build).expect("overlaps");

    assert_eq!(rows(&log), ["10", "20", "30"]);
}

#[test]
fn a_send_confirmed_after_a_newer_message_moves_into_place() {
    let mut log = with(&[10]);
    let nonce = send(&mut log, "a");
    log.receive(live(30), build);

    let change = log.confirm(&nonce, echo(20, &nonce), build);

    assert_eq!(rows(&log), ["10", "20", "30"]);
    assert_eq!(change, Some(Change::Moved { from: 2, to: 1 }));
}

#[test]
fn a_send_that_settles_first_goes_above_an_earlier_one_still_sending() {
    let mut log = with(&[10]);
    let first = send(&mut log, "a");
    let second = send(&mut log, "b");

    log.receive(echo(20, &second), build);

    assert_eq!(rows(&log), ["10", "20", "~a"]);
    assert!(log.confirm(&first, echo(30, &first), build).is_some());
    assert_eq!(rows(&log), ["10", "20", "30"]);
}

#[test]
fn a_deleted_message_stays_deleted_when_a_stale_page_brings_it_back() {
    let mut log = with(&[10, 20]);
    log.remove(&id(20));

    let page = [live(10), live(20)];
    log.catch_up(&page, false, shows, build).expect("overlaps");
    log.receive(live(20), build);

    assert_eq!(rows(&log), ["10"]);
}

#[test]
fn a_delete_before_its_create_hides_the_message() {
    let mut log = with(&[10]);
    assert_eq!(log.remove(&id(20)), None);

    log.receive(live(20), build);

    assert_eq!(rows(&log), ["10"]);
}

#[test]
fn a_live_message_newer_than_the_catch_up_page_stays() {
    let mut log = with(&[10]);
    log.receive(live(30), build);

    // Fetched before 30 was sent.
    let page = [live(10), live(20)];
    log.catch_up(&page, false, shows, build).expect("overlaps");

    assert_eq!(rows(&log), ["10", "20", "30"]);
}

#[test]
fn a_stale_page_or_create_does_not_undo_a_newer_edit() {
    let mut log = with(&[10]);
    log.update(edit(10, 2), build);

    log.catch_up(&[edit(10, 1)], false, shows, build);
    log.receive(live(10), build);
    log.update(edit(10, 1), build);

    assert_eq!(log.item(&id(10)), Some(&2));
}

#[test]
fn our_echo_and_the_confirmation_settle_one_message_in_either_order() {
    for echo_first in [true, false] {
        let mut log = with(&[10]);
        let nonce = send(&mut log, "a");
        let settle = |log: &mut Log, by_echo: bool| {
            if by_echo {
                log.receive(echo(20, &nonce), build);
            } else {
                log.confirm(&nonce, echo(20, &nonce), build);
            }
        };

        settle(&mut log, echo_first);
        settle(&mut log, !echo_first);

        assert_eq!(rows(&log), ["10", "20"], "echo first: {echo_first}");
    }
}

/// What can happen to a channel, with ids from a small range so that
/// operations collide often.
#[derive(Debug, Clone)]
enum Op {
    Live(u64),
    Send(u8),
    Echo(u8, u64),
    Confirm(u8, u64),
    Fail(u8),
    Retry(u8),
    Discard(u8),
    Edit(u64, u8),
    Delete(u64),
    Older(Vec<u64>),
    CatchUp(Vec<u64>, bool),
    Trim(usize, bool),
}

fn op() -> impl Strategy<Value = Op> {
    let id = 1u64..40;
    let nonce = 0u8..6;
    let page = proptest::collection::btree_set(1u64..40, 0..8)
        .prop_map(|ids| ids.into_iter().collect::<Vec<_>>());
    prop_oneof![
        3 => id.clone().prop_map(Op::Live),
        2 => nonce.clone().prop_map(Op::Send),
        2 => (nonce.clone(), id.clone()).prop_map(|(n, i)| Op::Echo(n, i)),
        2 => (nonce.clone(), id.clone()).prop_map(|(n, i)| Op::Confirm(n, i)),
        1 => nonce.clone().prop_map(Op::Fail),
        1 => nonce.clone().prop_map(Op::Retry),
        1 => nonce.prop_map(Op::Discard),
        2 => (id.clone(), 0u8..4).prop_map(|(i, v)| Op::Edit(i, v)),
        2 => id.prop_map(Op::Delete),
        1 => page.clone().prop_map(Op::Older),
        1 => (page, any::<bool>()).prop_map(|(p, w)| Op::CatchUp(p, w)),
        1 => (0usize..12, any::<bool>()).prop_map(|(l, f)| Op::Trim(l, f)),
    ]
}

fn apply(log: &mut Log, op: &Op, used: &mut HashSet<u8>) {
    let nonce = |n: &u8| Nonce::new(n.to_string());
    match op {
        Op::Live(i) => drop(log.receive(live(*i), build)),
        Op::Send(n) => {
            // A nonce is never reused.
            if used.insert(*n) {
                log.push_pending(user(ME), nonce(n), None, 0);
            }
        }
        Op::Echo(n, i) => drop(log.receive(echo(*i, &nonce(n)), build)),
        Op::Confirm(n, i) => drop(log.confirm(&nonce(n), echo(*i, &nonce(n)), build)),
        Op::Fail(n) => drop(log.fail(&nonce(n), "offline".into())),
        Op::Retry(n) => drop(log.retry(&nonce(n))),
        Op::Discard(n) => drop(log.remove_pending(&nonce(n))),
        Op::Edit(i, v) => drop(log.update(edit(*i, *v), build)),
        Op::Delete(i) => drop(log.remove(&id(*i))),
        Op::Older(ids) => {
            let page = ids.iter().copied().map(live).collect();
            log.prepend(page, fresh);
        }
        Op::CatchUp(ids, whole) => {
            let page: Vec<_> = ids.iter().copied().map(live).collect();
            drop(log.catch_up(&page, *whole, shows, build));
        }
        Op::Trim(limit, from_front) => drop(log.trim(*limit, *from_front)),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    /// Whatever arrives in whatever order, the log reads as a channel:
    /// sent messages once each, oldest first, then sends still going out,
    /// with nothing deleted coming back and no edit undone.
    #[test]
    fn the_log_stays_a_channel(ops in proptest::collection::vec(op(), 1..40)) {
        let mut log = Log::default();
        let mut used = HashSet::new();
        let mut deleted = HashSet::new();
        let mut shown: HashMap<u64, u8> = HashMap::new();
        for op in &ops {
            if let Op::Delete(i) = op {
                deleted.insert(*i);
            }
            apply(&mut log, op, &mut used);

            let sent: Vec<u64> = log.iter().filter_map(|s| s.delivery.id()).map(|i| i.get()).collect();
            prop_assert!(sent.windows(2).all(|w| w[0] < w[1]), "sent out of order {:?} after {:?}", rows(&log), op);
            let first_unsent = log.iter().position(|s| s.delivery.id().is_none()).unwrap_or(log.len());
            prop_assert!(log.iter().skip(first_unsent).all(|s| s.delivery.id().is_none()), "send above a sent message {:?} after {:?}", rows(&log), op);
            let nonces: Vec<&str> = log.iter().filter_map(|s| s.delivery.nonce()).map(Nonce::as_str).collect();
            prop_assert_eq!(nonces.iter().collect::<HashSet<_>>().len(), nonces.len());
            prop_assert!(sent.iter().all(|i| !deleted.contains(i)), "deleted came back {:?} after {:?}", rows(&log), op);
            for i in &sent {
                prop_assert_eq!(log.index_of(&id(*i)).map(|at| log.get(at).unwrap().delivery.id().unwrap().get()), Some(*i));
            }

            let now: HashMap<u64, u8> = log.iter().filter_map(|s| Some((s.delivery.id()?.get(), s.item))).collect();
            for (i, version) in &now {
                if let Some(before) = shown.get(i) {
                    prop_assert!(version >= before, "edit to {} undone after {:?}", i, op);
                }
            }
            shown = now;
        }
    }
}
