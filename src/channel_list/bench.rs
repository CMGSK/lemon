use std::collections::HashSet;
use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use gpui_kit::{AppContext as _, HeadlessAppContext, px, size};
use serde_json::json;

use super::voice_member_row::LiveVoiceMemberRow;
use super::voice_row::{Face, VoiceRow};
use super::{ChannelList, FlatRow, GuildView};
use crate::call::SpeakingState;
use crate::call::members::VoiceMembers;
use crate::members::profile_trigger::emit_from;
use crate::shell::guild_rail::GuildSelected;
use crate::widgets::loadable::Loadable;
use fluxer_client::Media;
use fluxer_model::{Channel, ChannelId, ChannelTree, GuildId, VoiceState};

fn guild_id(n: u64) -> GuildId {
    GuildId::new(n)
}

fn channel_id(n: u64) -> ChannelId {
    ChannelId::new(n)
}

pub(super) fn big_guild() -> GuildSelected {
    GuildSelected {
        id: guild_id(1),
        name: "Big Guild".into(),
        features: Vec::new().into(),
        icon: None,
        banner: None,
        owner_id: None,
        permissions: None,
    }
}

pub(super) fn make_tree(
    num_categories: usize,
    channels_per_cat: usize,
) -> (ChannelTree, Vec<ChannelId>) {
    let mut raw = Vec::with_capacity(num_categories * (channels_per_cat + 1));
    let mut voice_ids = Vec::new();
    let mut ch_idx = 0usize;
    for c in 0..num_categories {
        let cat_id = 1000 + c as u64;
        raw.push(
            serde_json::from_value::<Channel>(json!({
                "id": cat_id.to_string(),
                "type": 4,
                "name": format!("Category {c}"),
                "position": c as i32,
            }))
            .unwrap(),
        );
        for j in 0..channels_per_cat {
            let id = 2000 + ch_idx as u64;
            let is_voice = j % 10 == 9;
            if is_voice {
                voice_ids.push(channel_id(id));
            }
            let name = if ch_idx.is_multiple_of(3) {
                format!("🔥-channel-{ch_idx}")
            } else {
                format!("general-discussion-{ch_idx}")
            };
            raw.push(
                serde_json::from_value::<Channel>(json!({
                    "id": id.to_string(),
                    "type": if is_voice { 2 } else { 0 },
                    "name": name,
                    "parent_id": cat_id.to_string(),
                    "position": j as i32,
                    "bitrate": if is_voice { Some(64_000) } else { None },
                }))
                .unwrap(),
            );
            ch_idx += 1;
        }
    }
    (ChannelTree::new(raw), voice_ids)
}

pub(super) fn make_voice_state(
    guild: u64,
    channel: Option<u64>,
    conn: &str,
    user: u64,
    name: &str,
) -> VoiceState {
    serde_json::from_value(json!({
        "guild_id": guild.to_string(),
        "channel_id": channel.map(|id| id.to_string()),
        "connection_id": conn,
        "self_mute": false,
        "self_deaf": false,
        "mute": false,
        "deaf": false,
        "member": {
            "user": {
                "id": user.to_string(),
                "username": name,
            }
        }
    }))
    .unwrap()
}

#[core::prelude::v1::test]
#[ignore]
fn channel_list_benchmark() {
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(gpui_kit::assets::AllAssets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(|cx| {
        gpui_kit::component::init(cx);
        crate::settings::AppSettings::init(cx);
        lemon_theme::fonts::init(cx);
        lemon_components::emoji::init(cx);
    });

    let (tree, voice_ids) = make_tree(10, 30);
    let media = Media::new("https://media.example.test").unwrap();

    let voice = cx.new(|_| VoiceMembers::default());
    voice.update(&mut cx, |vm, cx| {
        let mut g0_states = Vec::new();
        for i in 0..50usize {
            let ch = &voice_ids[i % voice_ids.len()];
            g0_states.push(make_voice_state(
                1,
                Some(ch.get()),
                &format!("c_g0_{i}"),
                10_000 + i as u64,
                &format!("Speaker {i:02}"),
            ));
        }
        vm.replace_guild(&guild_id(1), g0_states, &media, cx);
        for g in 1..10usize {
            let mut states = Vec::new();
            for i in 0..50usize {
                states.push(make_voice_state(
                    g as u64 + 1,
                    Some(3000 + g as u64 * 10 + i as u64 % 5),
                    &format!("c_g{g}_{i}"),
                    10_000 + g as u64 * 100 + i as u64,
                    &format!("OtherUser {g}-{i}"),
                ));
            }
            vm.replace_guild(&guild_id(g as u64 + 1), states, &media, cx);
        }
    });

    let lookup_start = Instant::now();
    let mut total_members = 0usize;
    voice.read_with(&cx, |vm, _| {
        for _ in 0..1000 {
            for ch in &voice_ids {
                total_members += black_box(vm.in_channel(ch)).len();
            }
        }
    });
    black_box(total_members);
    let in_channel_30_us = lookup_start.elapsed().as_secs_f64() * 1e6 / 1000.0;

    let renders = Arc::new(AtomicUsize::new(0));
    let renders_view = renders.clone();
    let voice_clone = voice.clone();
    let speaking = cx.new(|_| SpeakingState::default());
    let speaking_for_row = speaking.clone();
    let first_member = voice.read_with(&cx, |vm, _| vm.in_channel(&voice_ids[0])[0].clone());
    let list_entity = std::rc::Rc::new(std::cell::RefCell::new(None));
    let list_slot = list_entity.clone();
    let window_handle: gpui_kit::AnyWindowHandle = cx
        .open_window(size(px(240.), px(800.)), move |window, cx| {
            let entity = cx.new(|cx| {
                let mut list = ChannelList::new(
                    voice_clone,
                    Media::new("https://media.example.test").unwrap(),
                    cx,
                );
                list.render_count = Some(renders_view);
                let tree = Loadable::Loaded(Arc::new(tree));
                let mut guild = GuildView::new(&big_guild(), tree, None);
                guild.selected = Some(channel_id(2000));
                list.guild = Some(guild);
                list.rebuild_rows(cx);
                let on_profile = emit_from(cx.weak_entity());
                let row = cx.new(|cx| {
                    LiveVoiceMemberRow::new(
                        first_member,
                        on_profile,
                        false,
                        true,
                        &speaking_for_row,
                        cx,
                    )
                });
                if let Some(guild) = &mut list.guild {
                    let row = VoiceRow::new(channel_id(2000), "bench".into(), Face::Live(row));
                    guild.rows.insert(1, FlatRow::Voice(row));
                    let old_len = guild.list_state.item_count();
                    guild.list_state.splice(0..old_len, guild.rows.len());
                }
                list
            });
            *list_slot.borrow_mut() = Some(entity.clone());
            cx.new(|cx| gpui_kit::base::Root::new(entity, window, cx))
        })
        .expect("open headless window")
        .into();
    let list_view = list_entity.borrow().clone().unwrap();

    let _ = cx.update_window(window_handle, |_, window, cx| window.draw(cx));

    let render_start = Instant::now();
    for i in 0..20usize {
        let target = channel_id(2001 + (i % 5) as u64);
        list_view.update(&mut cx, |list, cx| {
            if let Some(guild) = &mut list.guild {
                guild.selected = Some(target);
                for row in &mut guild.rows {
                    if let FlatRow::Channel {
                        channel, selected, ..
                    } = row
                    {
                        *selected = guild.selected == Some(channel.id);
                    }
                }
            }
            cx.notify();
        });
        let _ = cx.update_window(window_handle, |_, window, cx| window.draw(cx));
    }
    let render_300ch_ms = render_start.elapsed().as_secs_f64() * 1e3 / 20.0;

    renders.store(0, Ordering::Relaxed);
    let cross_start = Instant::now();
    for i in 0..60usize {
        let st = make_voice_state(
            6,
            Some(3050 + i as u64 % 5),
            &format!("c_g5_churn_{}", i % 10),
            20_000 + i as u64 % 10,
            "ChurnUser",
        );
        voice.update(&mut cx, |vm, cx| vm.apply(st, &media, cx));
        let _ = cx.update_window(window_handle, |_, window, cx| window.draw(cx));
    }
    let cross_guild_60_ms = cross_start.elapsed().as_secs_f64() * 1e3;
    let cross_guild_renders = renders.load(Ordering::Relaxed);

    renders.store(0, Ordering::Relaxed);
    let speak_start = Instant::now();
    for i in 0..60usize {
        let mut active = HashSet::new();
        if i.is_multiple_of(2) {
            active.insert("c_g0_0".to_owned());
        }
        speaking.update(&mut cx, |s, cx| s.set(active, cx));
        let _ = cx.update_window(window_handle, |_, window, cx| window.draw(cx));
    }
    let speaking_60_ms = speak_start.elapsed().as_secs_f64() * 1e3;
    let speaking_renders = renders.load(Ordering::Relaxed);

    println!(
        "BENCH {{\"in_channel_30_us\":{:.3},\"render_300ch_ms\":{:.3},\"cross_guild_60_ms\":{:.3},\"cross_guild_renders\":{},\"speaking_60_ms\":{:.3},\"speaking_renders\":{}}}",
        in_channel_30_us,
        render_300ch_ms,
        cross_guild_60_ms,
        cross_guild_renders,
        speaking_60_ms,
        speaking_renders,
    );
}
