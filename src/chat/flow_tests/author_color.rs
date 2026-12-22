use std::cell::Cell;
use std::rc::Rc;

use fluxer_client::GatewayEvent;
use fluxer_model::GuildId;
use gpui_kit::{AsyncApp, Entity};
use serde_json::{Value, json};

use super::app::{active_chat, run, select_channel, sent, wait_for_deliveries};
use crate::shell::main_view::MainView;

const GREEN: u32 = 0x22aa44;
const RED: u32 = 0xff0000;

fn apply(event: GatewayEvent, main: &Entity<MainView>, cx: &mut AsyncApp) {
    cx.update(|cx| main.update(cx, |main, cx| main.apply_live_for_test(event, cx)));
}

fn member(roles: &[&str], status: &str) -> GatewayEvent {
    let member = json!({
        "user": {"id": "5", "username": "kit"},
        "roles": roles,
        "presence": {"status": status},
    });
    GatewayEvent::GuildMember(GuildId::new(1), serde_json::from_value(member).unwrap())
}

fn from_kit(id: &str, webhook: Option<&str>) -> Value {
    let mut message = sent(id, "10", "hello", id);
    message["author"] = json!({"id": "5", "username": "kit"});
    message["webhook_id"] = json!(webhook);
    message
}

fn colors(main: &Entity<MainView>, cx: &mut AsyncApp) -> Vec<Option<u32>> {
    cx.update(|cx| active_chat(main, cx).read(cx).author_colors_for_test(cx))
}

#[test]
fn names_in_chat_follow_the_members_roles_and_nothing_else() {
    run(async |fixture, cx| {
        let main = &fixture.main;
        let role = |id: &str, color: u32, position: i32| json!({"id": id, "name": id, "color": color, "position": position});
        let described = json!({
            "id": "1",
            "roles": [role("7", GREEN, 1), role("8", RED, 2)],
        });
        fixture
            .guilds
            .set(vec![json!({"id": "1", "name": "Grove"})]);
        let described = serde_json::from_value(described).unwrap();
        apply(GatewayEvent::GuildVoiceStates(described), main, cx);
        for _ in 0..100 {
            if cx.update(|cx| main.read(cx).open_guild_for_test().is_some()) {
                break;
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(20))
                .await;
        }

        fixture.history.push("10", from_kit("100", None));
        fixture.history.push("10", from_kit("101", Some("9")));
        select_channel("10", "general", main, cx);
        wait_for_deliveries(main, &["sent", "sent"], cx).await;
        assert_eq!(colors(main, cx), [None, None]);

        let redraws = Rc::new(Cell::new(0));
        let _watching = cx.update(|cx| {
            let redraws = redraws.clone();
            let chat = active_chat(main, cx).clone();
            cx.observe(&chat, move |_, _| redraws.set(redraws.get() + 1))
        });

        apply(member(&["7"], "online"), main, cx);
        assert_eq!(colors(main, cx), [Some(GREEN), None]);
        assert_eq!(redraws.take(), 1);

        apply(member(&["7"], "idle"), main, cx);
        assert_eq!(redraws.take(), 0);

        apply(member(&["7", "8"], "idle"), main, cx);
        assert_eq!(colors(main, cx), [Some(RED), None]);
        assert_eq!(redraws.take(), 1);
        Ok(())
    });
}
