use std::time::Duration;

use fluxer_client::GatewayEvent;
use fluxer_model::{GuildId, Permissions, RoleChange, RoleId};
use gpui_kit::{AsyncApp, Entity};
use serde_json::{Value, json};

use super::app::run;
use crate::shell::main_view::MainView;

fn apply(event: GatewayEvent, main: &Entity<MainView>, cx: &mut AsyncApp) {
    cx.update(|cx| main.update(cx, |main, cx| main.apply_live_for_test(event, cx)));
}

fn described(id: &str) -> GatewayEvent {
    GatewayEvent::GuildVoiceStates(serde_json::from_value(json!({"id": id})).unwrap())
}

fn updated(id: &str) -> GatewayEvent {
    GatewayEvent::GuildFeatures(serde_json::from_value(json!({"id": id})).unwrap())
}

fn guild(id: &str, name: &str) -> Value {
    json!({"id": id, "name": name})
}

async fn wait_for_servers(
    rail: &[&str],
    open: Option<&str>,
    main: &Entity<MainView>,
    cx: &mut AsyncApp,
) {
    let mut seen = (Vec::new(), None);
    for _ in 0..100 {
        seen = cx.update(|cx| {
            let main = main.read(cx);
            let names = main.servers_for_test().read(cx).names_for_test();
            (
                names.into_iter().map(str::to_owned).collect(),
                main.open_guild_for_test().map(str::to_owned),
            )
        });
        if seen.0 == rail && seen.1.as_deref() == open {
            return;
        }
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    panic!("expected {rail:?} with {open:?} open, got {seen:?}");
}

#[test]
fn the_rail_follows_servers_joined_renamed_and_left() {
    run(async |fixture, cx| {
        let main = &fixture.main;

        fixture.guilds.set(vec![guild("1", "Grove")]);
        apply(described("1"), main, cx);
        wait_for_servers(&["Grove"], Some("Grove"), main, cx).await;

        fixture
            .guilds
            .set(vec![guild("1", "Orchard"), guild("2", "Pier")]);
        apply(updated("1"), main, cx);
        wait_for_servers(&["Orchard", "Pier"], Some("Orchard"), main, cx).await;

        apply(GatewayEvent::GuildRemoved(GuildId::new(2)), main, cx);
        wait_for_servers(&["Orchard"], Some("Orchard"), main, cx).await;
        apply(GatewayEvent::GuildRemoved(GuildId::new(1)), main, cx);
        wait_for_servers(&[], None, main, cx).await;
        Ok(())
    });
}

#[test]
fn a_new_session_finds_servers_joined_and_left_while_offline() {
    run(async |fixture, cx| {
        let main = &fixture.main;
        fixture.guilds.set(vec![guild("1", "Grove")]);
        apply(described("1"), main, cx);
        wait_for_servers(&["Grove"], Some("Grove"), main, cx).await;

        fixture.guilds.set(vec![guild("2", "Pier")]);
        apply(GatewayEvent::SessionStarted, main, cx);
        wait_for_servers(&["Pier"], None, main, cx).await;
        Ok(())
    });
}

#[test]
fn a_server_keeps_up_with_its_roles_before_and_after_it_opens() {
    run(async |fixture, cx| {
        let main = &fixture.main;
        let role = |name: &str| json!({"id": "7", "name": name, "color": 0, "position": 1});
        let renamed = |name: &str| {
            let role = serde_json::from_value(role(name)).unwrap();
            GatewayEvent::GuildRoles(GuildId::new(1), RoleChange::Upserted(vec![role]))
        };
        let shown = |cx: &mut AsyncApp| {
            cx.update(|cx| main.read(cx).open_role_for_test(RoleId::new(7), cx))
        };

        fixture.guilds.set(vec![guild("1", "Grove")]);
        let described = json!({"id": "1", "roles": [role("mods")]});
        let described = serde_json::from_value(described).unwrap();
        apply(GatewayEvent::GuildVoiceStates(described), main, cx);
        apply(renamed("helpers"), main, cx);
        wait_for_servers(&["Grove"], Some("Grove"), main, cx).await;
        assert_eq!(shown(cx).as_deref(), Some("helpers"));

        apply(renamed("keepers"), main, cx);
        assert_eq!(shown(cx).as_deref(), Some("keepers"));

        let removed = RoleChange::Removed(RoleId::new(7));
        apply(GatewayEvent::GuildRoles(GuildId::new(1), removed), main, cx);
        assert_eq!(shown(cx), None);
        Ok(())
    });
}

#[test]
fn community_emoji_settings_follow_roles_from_the_member_directory() {
    run(async |fixture, cx| {
        let main = &fixture.main;
        fixture.guilds.set(vec![guild("1", "Grove")]);
        let snapshot = serde_json::from_value(json!({
            "id": "1",
            "roles": [{
                "id": "7", "name": "artists", "color": 0, "position": 1,
                "permissions": Permissions::CREATE_EXPRESSIONS.bits().to_string()
            }]
        }))?;
        apply(GatewayEvent::GuildVoiceStates(snapshot), main, cx);
        wait_for_servers(&["Grove"], Some("Grove"), main, cx).await;

        let shown =
            |cx: &mut AsyncApp| cx.update(|cx| main.read(cx).emoji_settings_shown_for_test(cx));
        let members = |roles: &[&str]| {
            GatewayEvent::MembersChunk(
                serde_json::from_value(json!({
                    "guild_id": "1",
                    "members": [{"user": {"id": "1", "username": "fixture"}, "roles": roles}]
                }))
                .expect("member chunk"),
            )
        };

        assert!(!shown(cx));
        apply(members(&["7"]), main, cx);
        assert!(shown(cx));
        apply(members(&[]), main, cx);
        assert!(!shown(cx));
        Ok(())
    });
}
