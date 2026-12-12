mod category_header;
mod channel_icon;
mod channel_row;
mod guild_header;
mod voice_member_row;

use std::collections::HashSet;

use gpui_kit::component::{ActiveTheme as _, spinner::Spinner};
use gpui_kit::*;

use crate::api::{Channel, ChannelId, ChannelKind, ChannelTree, Session};
use crate::components::chat::Author;
use crate::components::context_menu::UserMenu;
use crate::components::guild_rail::GuildSelected;
use crate::components::loadable::Loadable;
use crate::components::profile_trigger::{ProfileRequested, emit_from};
use crate::components::user_panel::UserPanel;
use crate::components::voice_members::VoiceMembers;
use crate::runtime::spawn_request;
use crate::voice::VoiceCall;
use category_header::CategoryHeader;
use channel_row::ChannelRow;
use guild_header::GuildHeader;
use voice_member_row::VoiceMemberRow;

pub struct ChannelList {
    session: Session,
    me: Author,
    guild: Option<GuildView>,
    voice: Entity<VoiceMembers>,
    user_menu: UserMenu,
    call: Option<(Entity<VoiceCall>, Subscription)>,
    _voice_observed: Subscription,
}

struct GuildView {
    name: SharedString,
    banner: Option<SharedString>,
    channels: Loadable<ChannelTree>,
    selected: Option<ChannelId>,
    collapsed: HashSet<usize>,
    _load: Task<()>,
}

#[derive(Clone)]
pub struct ChannelSelected {
    pub id: ChannelId,
    pub kind: ChannelKind,
    pub name: SharedString,
    pub bitrate: Option<i64>,
}

impl EventEmitter<ChannelSelected> for ChannelList {}

pub(super) struct SettingsRequested;

impl EventEmitter<SettingsRequested> for ChannelList {}

impl EventEmitter<ProfileRequested> for ChannelList {}

impl ChannelList {
    pub(super) fn new(
        session: Session,
        me: Author,
        voice: Entity<VoiceMembers>,
        user_menu: UserMenu,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            session,
            me,
            guild: None,
            _voice_observed: cx.observe(&voice, |_, _, cx| cx.notify()),
            voice,
            user_menu,
            call: None,
        }
    }

    pub fn set_call(&mut self, call: Option<Entity<VoiceCall>>, cx: &mut Context<Self>) {
        self.call = call.map(|call| {
            let observed = cx.observe(&call, |_, _, cx| cx.notify());
            (call, observed)
        });
        cx.notify();
    }

    pub fn show_guild(&mut self, guild: &GuildSelected, window: &Window, cx: &mut Context<Self>) {
        let (session, id) = (self.session.clone(), guild.id.clone());
        let load = spawn_request(
            window,
            cx,
            async move { session.channels(&id).await },
            |this, result, _, cx| {
                if let Some(guild) = &mut this.guild {
                    guild.channels = result.into();
                    cx.notify();
                }
            },
        );
        self.guild = Some(GuildView {
            name: guild.name.clone(),
            banner: guild.banner.clone(),
            channels: Loadable::Loading,
            selected: None,
            collapsed: HashSet::new(),
            _load: load,
        });
        cx.notify();
    }

    fn select(&mut self, channel: ChannelSelected, cx: &mut Context<Self>) {
        let Some(guild) = &mut self.guild else {
            return;
        };
        if guild.selected.as_ref() == Some(&channel.id) {
            return;
        }
        guild.selected = Some(channel.id.clone());
        cx.emit(channel);
        cx.notify();
    }

    fn toggle_category(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(guild) = &mut self.guild {
            if !guild.collapsed.remove(&index) {
                guild.collapsed.insert(index);
            }
            cx.notify();
        }
    }

    fn render_rows(&self, guild: &GuildView, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tree = match &guild.channels {
            Loadable::Loading => {
                let spinner = div().flex().justify_center().py_4().child(Spinner::new());
                return vec![spinner.into_any_element()];
            }
            Loadable::Failed(error) => {
                let error = div()
                    .px_4()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(error.clone());
                return vec![error.into_any_element()];
            }
            Loadable::Loaded(tree) => tree,
        };
        let selected = guild.selected.as_ref();
        let mut rows: Vec<AnyElement> = tree
            .uncategorized
            .iter()
            .flat_map(|channel| self.render_channel(channel, selected, cx))
            .collect();
        for (index, category) in tree.categories.iter().enumerate() {
            let collapsed = guild.collapsed.contains(&index);
            rows.push(
                CategoryHeader::new(
                    ("category", index),
                    category.name.clone().into(),
                    collapsed,
                    cx.listener(move |this, _, _, cx| this.toggle_category(index, cx)),
                )
                .into_any_element(),
            );
            rows.extend(
                category
                    .channels
                    .iter()
                    .filter(|channel| !collapsed || selected == Some(&channel.id))
                    .flat_map(|channel| self.render_channel(channel, selected, cx)),
            );
        }
        rows
    }

    /// The channel's row, followed by whoever is in it.
    fn render_channel(
        &self,
        channel: &Channel,
        selected: Option<&ChannelId>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = vec![Self::render_row(channel, selected, cx)];
        if channel.kind == ChannelKind::Voice {
            rows.extend(self.render_voice_members(&channel.id, cx));
        }
        rows
    }

    /// Whoever is in the channel, under its row. Who is speaking is only
    /// known for the call this session is in.
    fn render_voice_members(&self, channel: &ChannelId, cx: &Context<Self>) -> Option<AnyElement> {
        let members = self.voice.read(cx).in_channel(channel);
        if members.is_empty() {
            return None;
        }
        let call = self.call.as_ref().map(|(call, _)| call.read(cx));
        let on_profile = emit_from(cx.weak_entity());
        let rows = members.into_iter().map(|member| {
            let id = member.connection_id.as_ref();
            let speaking = call.is_some_and(|call| call.speaking().contains(id));
            let current = call.and_then(VoiceCall::connection_id) == Some(id);
            VoiceMemberRow::new(
                member.connection_id.clone(),
                member.author,
                on_profile.clone(),
                self.user_menu.clone(),
            )
            .muted(member.muted, member.deafened)
            .speaking(speaking)
            .current(current)
        });
        // Fluxer indents the list 1.5rem, putting avatars 1rem past channel icons.
        let list = div()
            .mt_1()
            .ml_6()
            .mr_2()
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(rows);
        Some(list.into_any_element())
    }

    fn render_row(
        channel: &Channel,
        selected: Option<&ChannelId>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name: SharedString = channel.name.clone().unwrap_or_default().into();
        let is_selected = selected == Some(&channel.id);
        let row = ChannelRow::new(
            SharedString::from(channel.id.as_str().to_owned()),
            channel.kind,
            name.clone(),
        )
        .selected(is_selected);
        let opens = matches!(
            channel.kind,
            ChannelKind::Text | ChannelKind::Announcement | ChannelKind::Voice
        );
        if !opens || is_selected {
            return row.into_any_element();
        }
        let selection = ChannelSelected {
            id: channel.id.clone(),
            kind: channel.kind,
            name,
            bitrate: channel.bitrate,
        };
        row.on_click(cx.listener(move |this, _, _, cx| this.select(selection.clone(), cx)))
            .into_any_element()
    }
}

impl Render for ChannelList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (header, rows) = match &self.guild {
            Some(guild) => (
                Some(GuildHeader::new(guild.name.clone(), guild.banner.clone())),
                self.render_rows(guild, cx),
            ),
            None => (None, Vec::new()),
        };
        div()
            .w(px(240.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(cx.theme().sidebar)
            .border_l_1()
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .children(header)
            .child(
                div()
                    .id("channels")
                    .flex_1()
                    .min_h_0()
                    .py_2()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(UserPanel::new(
                self.me.clone(),
                self.call.as_ref().map(|(call, _)| call.clone()),
                self.user_menu.clone(),
                cx.listener(|_, _, _, cx| cx.emit(SettingsRequested)),
            ))
    }
}
