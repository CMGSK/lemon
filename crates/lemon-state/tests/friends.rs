use fluxer_model::{Relationship, RelationshipKind, User, UserId};
use lemon_state::{Friends, Outcome, Presence};
use serde_json::json;

const FRIEND: u8 = 1;
const INCOMING: u8 = 3;
const OUTGOING: u8 = 4;

fn id(id: u64) -> UserId {
    serde_json::from_value(json!(id.to_string())).expect("user id")
}

fn user_json(id: u64) -> serde_json::Value {
    json!({"id": id.to_string(), "username": format!("user{id}")})
}

fn user(id: u64) -> User {
    serde_json::from_value(user_json(id)).expect("user")
}

fn with(id: u64, kind: u8) -> Relationship {
    serde_json::from_value(json!({"id": id.to_string(), "type": kind, "user": user_json(id)}))
        .expect("relationship")
}

fn bare(id: u64, kind: u8) -> Relationship {
    serde_json::from_value(json!({"id": id.to_string(), "type": kind})).expect("relationship")
}

fn kind(friends: &Friends, user: u64) -> Option<&'static str> {
    friends.kind(&id(user)).map(|kind| match kind {
        RelationshipKind::Friend => "friend",
        RelationshipKind::Incoming => "incoming",
        RelationshipKind::Outgoing => "outgoing",
        RelationshipKind::Other => "other",
    })
}

fn listed(friends: &Friends) -> Vec<String> {
    let mut names: Vec<_> = friends
        .people()
        .map(|person| person.name.to_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn an_event_while_the_list_loads_outlasts_the_older_answer() {
    let mut friends = Friends::default();
    friends.replace(vec![with(3, FRIEND)], Vec::new());
    friends.start_load();
    friends.changed(with(2, FRIEND));
    friends.removed(id(3));
    friends.finish_load(Some(vec![
        with(2, OUTGOING),
        with(3, FRIEND),
        with(4, FRIEND),
    ]));

    assert_eq!(kind(&friends, 2), Some("friend"));
    assert_eq!(kind(&friends, 3), None);
    assert_eq!(kind(&friends, 4), Some("friend"));
    assert!(!friends.is_loading());
}

#[test]
fn a_loaded_list_drops_who_it_no_longer_has_and_a_failed_one_keeps_all() {
    let mut friends = Friends::default();
    friends.replace(vec![with(2, FRIEND), with(5, FRIEND)], Vec::new());
    friends.start_load();
    friends.finish_load(None);
    assert_eq!(listed(&friends), ["user2", "user5"]);

    friends.start_load();
    friends.finish_load(Some(vec![with(2, FRIEND)]));
    assert_eq!(listed(&friends), ["user2"]);
}

#[test]
fn a_request_answer_does_not_undo_an_event_that_came_while_it_was_out() {
    let mut friends = Friends::default();
    friends.replace(vec![with(2, INCOMING), with(3, INCOMING)], Vec::new());

    friends.start_action();
    assert!(friends.is_acting());
    friends.removed(id(2));
    friends.finish_action(Some(Outcome::Changed(with(2, FRIEND))));
    assert_eq!(kind(&friends, 2), None);

    friends.start_action();
    friends.finish_action(Some(Outcome::Changed(with(3, FRIEND))));
    assert_eq!(kind(&friends, 3), Some("friend"));
    assert!(!friends.is_acting());
}

#[test]
fn a_request_answered_while_the_list_loads_outlasts_the_load() {
    let mut friends = Friends::default();
    friends.start_load();
    friends.start_action();
    friends.finish_action(Some(Outcome::Changed(with(2, OUTGOING))));
    friends.finish_load(Some(Vec::new()));

    assert_eq!(kind(&friends, 2), Some("outgoing"));
}

#[test]
fn an_entry_without_its_user_keeps_the_one_already_known() {
    let mut friends = Friends::default();
    friends.replace(
        vec![bare(2, INCOMING), bare(3, FRIEND)],
        vec![user(2), user(3)],
    );
    assert_eq!(listed(&friends), ["user2", "user3"]);

    friends.changed(bare(2, FRIEND));
    friends.replace(vec![bare(2, FRIEND), bare(3, FRIEND)], Vec::new());
    friends.start_load();
    friends.finish_load(Some(vec![bare(2, FRIEND), bare(3, FRIEND)]));

    assert_eq!(listed(&friends), ["user2", "user3"]);
    assert_eq!(kind(&friends, 2), Some("friend"));
}

#[test]
fn a_nickname_names_a_person_unless_it_is_empty() {
    let mut friends = Friends::default();
    let mut nicknamed = with(2, FRIEND);
    nicknamed.nickname = Some("Bee".into());
    let mut blank = with(3, FRIEND);
    blank.nickname = Some(String::new());
    friends.replace(vec![nicknamed, blank], Vec::new());

    assert_eq!(listed(&friends), ["Bee", "user3"]);
}

#[test]
fn friends_fluxer_says_nothing_about_are_offline_and_strangers_unknown() {
    let mut friends = Friends::default();
    friends.replace(vec![with(2, FRIEND)], Vec::new());
    friends.replace_presences([(id(9), "online", false)]);

    assert_eq!(friends.presence(&id(2)), Some(Presence::Offline));
    assert_eq!(friends.presence(&id(9)), Some(Presence::Online));
    assert_eq!(friends.presence(&id(8)), None);

    assert!(friends.update_presences([(id(2), "dnd", false)]));
    assert!(!friends.update_presences([(id(2), "dnd", false)]));
    assert_eq!(
        friends.people().next().map(|person| person.presence),
        Some(Presence::Busy)
    );

    assert!(friends.update_presences([(id(9), "offline", false)]));
    assert_eq!(friends.presence(&id(9)), None);
    assert!(!friends.update_presences([(id(9), "invisible", false)]));

    friends.replace_presences([]);
    assert_eq!(friends.presence(&id(2)), Some(Presence::Offline));
}

#[test]
fn only_someone_online_shows_as_on_mobile() {
    let on_mobile = |status| Presence::from_status(status, true);
    assert_eq!(on_mobile(Some("online")), Presence::Mobile);
    assert_eq!(on_mobile(Some("idle")), Presence::Idle);
    assert_eq!(on_mobile(Some("dnd")), Presence::Busy);
    assert_eq!(on_mobile(Some("offline")), Presence::Offline);
    assert_eq!(on_mobile(Some("invisible")), Presence::Offline);
    assert_eq!(on_mobile(None), Presence::Offline);
    assert_eq!(
        Presence::from_status(Some("online"), false),
        Presence::Online
    );
}

#[test]
fn switching_to_the_phone_is_a_change() {
    let mut friends = Friends::default();
    friends.replace_presences([(id(2), "online", false)]);

    assert!(friends.update_presences([(id(2), "online", true)]));
    assert_eq!(friends.presence(&id(2)), Some(Presence::Mobile));
    assert!(!friends.update_presences([(id(2), "online", true)]));
}
