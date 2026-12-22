use gpui_kit::component::spinner::Spinner;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::ChannelList;
use super::category_header::CategoryHeader;
use super::channel_row::ChannelRow;
use super::flat_row::FlatRow;
use super::fold::Fold;
use super::guild_view::GuildView;
use super::row_builder::RowBuilder;
use super::voice_member_row::VoiceMemberRow;
use super::voice_row::{self, Face, Moving};
use crate::members::profile_trigger::{ProfileHandler, emit_from};
use crate::prefetch::Pointing;
use crate::widgets::loadable::Loadable;
use fluxer_model::{ChannelId, ChannelKind};
use lemon_components::overlay::shield;
use lemon_components::smooth_scroll::SmoothScroll;
use lemon_theme::motion::Glide;
use lemon_theme::tokens::Tokens;

impl ChannelList {
    fn toggle_category(&mut self, category: ChannelId, cx: &mut Context<Self>) {
        let Some(guild) = &mut self.guild else {
            return;
        };
        let opening = guild.collapsed.remove(&category);
        if opening {
            self.rebuild_rows(cx);
        } else {
            if guild.fold.take().is_some() {
                self.rebuild_rows(cx);
            }
            if let Some(guild) = &mut self.guild {
                guild.collapsed.insert(category);
            }
        }
        let Some(guild) = &mut self.guild else {
            return;
        };
        let rows = guild.category_rows(&category);
        if let Some(FlatRow::Category { collapsed, .. }) = rows
            .start
            .checked_sub(1)
            .and_then(|header| guild.rows.get_mut(header))
        {
            *collapsed = !opening;
        }
        guild.fold = Some(Fold::new(rows, opening));
        cx.notify();
    }

    pub(super) fn drive_fold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(guild) = &mut self.guild else {
            return;
        };
        let Some(fold) = &guild.fold else {
            return;
        };
        let header = fold.rows.start.saturating_sub(1);
        guild.list_state.remeasure_items(header..fold.rows.end);
        if fold.progress(window, cx) < 1. {
            return;
        }
        let closed = !fold.opening;
        guild.fold = None;
        if closed {
            self.rebuild_rows(cx);
        }
    }

    pub(super) fn drive_voices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(guild) = &mut self.guild else {
            return;
        };
        let now = cx.background_executor().now();
        match voice_row::drive(&mut guild.rows, &guild.list_state, now) {
            Moving::Done => {}
            Moving::Running => window.request_animation_frame(),
            Moving::Left => {
                self.rebuild_rows(cx);
                window.request_animation_frame();
            }
        }
    }

    pub(super) fn rebuild_rows(&mut self, cx: &mut Context<Self>) -> bool {
        let known = std::mem::take(&mut self.live_rows);
        let Some(guild) = &mut self.guild else {
            return false;
        };
        let folding = guild.fold.take();
        if let Some(fold) = &folding {
            guild.list_state.remeasure_items(fold.rows.clone());
        }
        let Loadable::Loaded(tree) = &guild.channels else {
            return guild.show(Vec::new());
        };
        let call = self.call.as_ref().map(|(call, _)| call.clone());
        let mut built = RowBuilder::new(known, self.voice.clone(), call, guild.selected, cx);
        built.tree(tree, &guild.collapsed, cx);
        self.live_rows = built.live;
        if !cx.reduce_motion() {
            let now = cx.background_executor().now();
            voice_row::weave(&guild.rows, &mut built.rows, now);
        }
        guild.show(built.rows) || folding.is_some()
    }

    fn render_flat_row(
        &self,
        index: usize,
        view: &WeakEntity<Self>,
        on_profile: &ProfileHandler,
        glide: &Glide,
    ) -> AnyElement {
        let Some(row) = self.guild.as_ref().and_then(|g| g.rows.get(index)) else {
            return div().into_any_element();
        };
        match row {
            FlatRow::Category {
                id,
                name,
                collapsed,
            } => {
                let category = *id;
                let view = view.clone();
                CategoryHeader::new(
                    ("category", category.get()),
                    name.clone(),
                    *collapsed,
                    move |_, _, cx| {
                        view.update(cx, |this, cx| this.toggle_category(category, cx))
                            .ok();
                    },
                )
                .into_any_element()
            }
            FlatRow::Channel {
                channel,
                element_id,
                selected,
            } => {
                let row = ChannelRow::new(element_id.clone(), channel.kind, channel.name.clone())
                    .selected(selected.then(|| glide.clone()));
                let voice = channel.kind == ChannelKind::Voice;
                if !(voice || channel.kind.has_messages()) || (*selected && !voice) {
                    return row.into_any_element();
                }
                let (clicked, selection) = (view.clone(), channel.clone());
                let row = row.on_click(move |_, _, cx| {
                    let selection = selection.clone();
                    clicked
                        .update(cx, |this, cx| this.select(selection, cx))
                        .ok();
                });
                if voice {
                    return row.into_any_element();
                }
                let (pointed, at) = (view.clone(), channel.id);
                row.on_hover(move |entered, _, cx| {
                    let pointing = Pointing {
                        at,
                        entered: *entered,
                    };
                    pointed.update(cx, |_, cx| cx.emit(pointing)).ok();
                })
                .into_any_element()
            }
            FlatRow::Voice(row) => {
                let person = match &row.face {
                    Face::Live(row) => row.clone().into_any_element(),
                    Face::Plain(member) => {
                        VoiceMemberRow::from_member(member.clone(), on_profile.clone())
                            .into_any_element()
                    }
                };
                div()
                    .when(row.gone, |row| row.relative())
                    .pt(px(2.))
                    .px(px(6.))
                    .child(person)
                    .children(row.gone.then(shield))
                    .into_any_element()
            }
        }
    }

    pub(super) fn render_body(
        &self,
        guild: &GuildView,
        glide: &Glide,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match &guild.channels {
            Loadable::Loading => div()
                .flex()
                .justify_center()
                .py_4()
                .child(Spinner::new())
                .into_any_element(),
            Loadable::Failed(error) => div()
                .px_4()
                .text_sm()
                .text_color(Tokens::get(cx).danger)
                .child(error.clone())
                .into_any_element(),
            Loadable::Loaded(_) => {
                let view = cx.entity();
                let weak = cx.weak_entity();
                let on_profile = emit_from(weak.clone());
                let glide = glide.clone();
                let rows = list(guild.list_state.clone(), move |index, window, cx| {
                    let this = view.read(cx);
                    let row = this.render_flat_row(index, &weak, &on_profile, &glide);
                    let Some(guild) = &this.guild else {
                        return row;
                    };
                    let folding = guild
                        .fold
                        .as_ref()
                        .and_then(|fold| fold.shown(&guild.rows, index, window, cx));
                    let moving = match guild.rows.get(index) {
                        Some(FlatRow::Voice(row)) => row.shown(window, cx),
                        _ => None,
                    };
                    let Some(shown) = folding.into_iter().chain(moving).reduce(f32::min) else {
                        return row;
                    };
                    div()
                        .h(px(guild.rows[index].height() * shown))
                        .overflow_hidden()
                        .opacity(shown)
                        .child(row)
                        .into_any_element()
                })
                .size_full()
                .py_2();
                SmoothScroll::new(
                    SharedString::from(format!("channels-smooth-{}", guild.id)),
                    &guild.list_state,
                    rows,
                )
                .into_any_element()
            }
        }
    }
}
