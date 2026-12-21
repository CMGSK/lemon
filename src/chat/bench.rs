//! Release benchmark for the timeline under live traffic: a 5,000 message
//! channel taking new messages, edits, sends, deletes and catch-ups.
//! `bench/timeline.sh` runs it.

use std::hint::black_box;
use std::time::Instant;

use serde_json::json;

use super::composer::Submit;
use super::send_queue::Pending;
use super::timeline::{Author, Timeline};
use fluxer_client::Media;
use fluxer_model::{Message, MessageId};

const HELD: u64 = 5_000;

fn message(id: u64, author: u64, edited: Option<u64>) -> Message {
    let edited = edited.map(|second| {
        format!(
            "2026-01-02T{:02}:{:02}:{:02}Z",
            second / 3600,
            second / 60 % 60,
            second % 60
        )
    });
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": "10",
        "type": 0,
        "content": format!("Hello world message #{id}"),
        "timestamp": "2026-01-01T12:00:00Z",
        "edited_timestamp": edited,
        "author": { "id": author.to_string(), "username": format!("user{author}") },
        "mentions": [],
        "attachments": [],
        "embeds": []
    }))
    .unwrap()
}

/// Ids spread evenly over the held range, so lookups are not all at the tail.
fn spread(count: u64, low: u64) -> impl Iterator<Item = u64> {
    (0..count).map(move |i| low + (i * 7_919) % HELD)
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1e3
}

#[test]
#[ignore]
fn timeline_traffic_benchmark() {
    let media = Media::new("https://media.example.test");
    let me = Author {
        id: serde_json::from_value(json!("1")).unwrap(),
        name: "me".into(),
        avatar: None,
    };

    // Scrollback order: newest page first, each page oldest first.
    let pages: Vec<Vec<Message>> = (0..HELD / 50)
        .rev()
        .map(|page| {
            (1..=50)
                .map(|m| message(page * 50 + m, 2 + m % 5, None))
                .collect()
        })
        .collect();
    let mut timeline = Timeline::default();
    let start = Instant::now();
    for page in pages {
        black_box(timeline.prepend(page, &media));
    }
    let prepend_5k_ms = ms(start);
    assert_eq!(timeline.len() as u64, HELD);

    // Live creates, trimmed to the held size as the view does.
    let live: Vec<Message> = (HELD + 1..=HELD + 2_000)
        .map(|id| message(id, 2 + id % 5, None))
        .collect();
    let start = Instant::now();
    for message in live {
        black_box(timeline.receive(message, &media));
        black_box(timeline.trim(HELD as usize, true));
    }
    let receive_2k_ms = ms(start);
    let low = timeline.oldest_id().unwrap().get();

    // Edits all over the held range.
    let edits: Vec<Message> = spread(2_000, low)
        .zip(1..)
        .map(|(id, second)| message(id, 2 + id % 5, Some(second)))
        .collect();
    let start = Instant::now();
    for message in edits {
        black_box(timeline.update(message, &media));
    }
    let update_2k_ms = ms(start);

    // Lookups, as reactions and the view's row keys do.
    let ids: Vec<MessageId> = spread(10_000, low).map(MessageId::new).collect();
    let start = Instant::now();
    for id in &ids {
        black_box(timeline.index_of(id));
    }
    let index_of_10k_ms = ms(start);

    // Our sends, each overtaken by someone else's message before it confirms.
    let mut next = HELD + 2_001;
    let sends: Vec<(Pending, Message, Message)> = (0..200)
        .map(|_| {
            let send = Pending::new(Submit {
                text: "hi".into(),
                uploads: Vec::new(),
                mentioned: Vec::new(),
                reply: None,
            });
            let ours = message(next, 1, None);
            let theirs = message(next + 1, 3, None);
            next += 2;
            (send, theirs, ours)
        })
        .collect();
    let start = Instant::now();
    for (send, theirs, ours) in sends {
        timeline.push_pending(me.clone(), &send);
        black_box(timeline.receive(theirs, &media));
        black_box(timeline.confirm(&send.nonce, ours, &media));
    }
    let send_200_ms = ms(start);

    // Deletes all over the held range.
    let low = timeline.oldest_id().unwrap().get();
    let deletes: Vec<MessageId> = spread(500, low).map(MessageId::new).collect();
    let start = Instant::now();
    for id in &deletes {
        black_box(timeline.remove(id));
    }
    let remove_500_ms = ms(start);

    // Reconnects that bring back the newest page, already shown.
    let newest = timeline.newest_id().unwrap().get();
    let page: Vec<Message> = (newest - 49..=newest)
        .map(|id| message(id, 3, None))
        .collect();
    let start = Instant::now();
    for _ in 0..100 {
        black_box(timeline.catch_up(&page, false, &media));
    }
    let catch_up_100_ms = ms(start);

    println!(
        "BENCH {}",
        json!({
            "prepend_5k_ms": prepend_5k_ms,
            "receive_2k_ms": receive_2k_ms,
            "update_2k_ms": update_2k_ms,
            "index_of_10k_ms": index_of_10k_ms,
            "send_200_ms": send_200_ms,
            "remove_500_ms": remove_500_ms,
            "catch_up_100_ms": catch_up_100_ms,
        })
    );
}
