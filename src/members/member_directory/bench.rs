use serde_json::json;

use super::{MemberDirectory, upsert_member};
use fluxer_client::Media;
use fluxer_model::{GuildId, GuildMember, UserId};
use lemon_bench::report;

const MEMBERS: u64 = 50_000;

fn anonymous_kib() -> usize {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("RssAnon:"))
        .and_then(|value| value.split_whitespace().next()?.parse().ok())
        .unwrap()
}

#[test]
#[ignore = "benchmark"]
fn memory_of_a_large_server() {
    let mut directory = MemberDirectory::new(Media::new("https://media.test/").unwrap());
    let guild = GuildId::new(1);
    let mut member: GuildMember =
        serde_json::from_value(json!({ "user": { "id": "1", "username": "test" }, "roles": [] }))
            .unwrap();
    let start = anonymous_kib();
    let entry = directory.guilds.entry(guild).or_default();
    for i in 0..MEMBERS {
        member.user.id = UserId::new(100_000_000_000_000_000 + i);
        member.user.username = format!("member{i}");
        member.user.global_name = i.is_multiple_of(2).then(|| format!("Member {i}"));
        member.user.avatar = (!i.is_multiple_of(3)).then(|| format!("{i:032x}"));
        upsert_member(entry, &member, false);
    }
    let cached = anonymous_kib();
    assert_eq!(directory.search(&guild, "mem", &[], 10).len(), 10);
    let searched = anonymous_kib();
    report(json!({
        "members": MEMBERS,
        "cached_kib": cached.saturating_sub(start),
        "after_search_kib": searched.saturating_sub(start),
    }));
}
