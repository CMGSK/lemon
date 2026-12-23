mod call;
mod cover;
mod fetch_ahead;
mod lemons;
mod live;
mod members;
mod navigation;
mod overlays;
mod popups;
mod settings;
#[cfg(test)]
mod tests;
mod theater;

use std::collections::HashMap;
use std::time::Instant;

use gpui_kit::component::input::Paste;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use self::call::Call;
use self::fetch_ahead::Aim;
use self::members::GuildMembers;
use self::overlays::OpenOverlay;
use self::theater::Screening;
use crate::auth::sign_out_button::SignOutButton;
use crate::call::lobby::VoiceLobby;
use crate::call::members::VoiceMembers;
use crate::call::panel::ShowCall;
use crate::channel_list::{
    ChannelList, ChannelSelected, CloseDmRequested, EmojiSettingsRequested, FriendsSelected,
};
use crate::chat::{Author, ChannelView, SendFinished, SendQueue, Theater};
use crate::context_menu::CurrentUser;
use crate::emoji::picker::EmojiPicker;
use crate::emoji::server_emotes::GuildEmotes;
use crate::friends::{Friends, FriendsPane};
use crate::lemonade::flood::LemonFlood;
use crate::lemonade::juice::LemonJuice;
use crate::media::image_lru::ImageLru;
use crate::members::guild_roles::GuildRoles;
use crate::members::member_directory::{MemberDirectory, MemberRolesUpdated};
use crate::members::member_drawer::MemberDrawer;
use crate::members::profile_card::ProfileCard;
use crate::prefetch::lookahead::Lookahead;
use crate::prefetch::remembered::Remembered;
use crate::prefetch::{Intent, Pointing};
use crate::runtime::RUNTIME;
use crate::settings::AppSettings;
use crate::settings::overlay::{Page, SettingsDoor};
use crate::shell::dock::{Dock, SettingsRequested};
use crate::shell::guild_rail::{GuildChanged, GuildRail, GuildSelected, HomeSelected};
use crate::shell::sidebar_resize::{self, SidebarDrag};
use crate::stream::share_picker::ShareDoor;
use fluxer_client::{Authenticated, Gateway, Session};
use fluxer_model::{AccountLimits, ChannelId, GuildId, GuildRole, UserId};
use lemon_components::emoji;
use lemon_components::overlay::{Leaving, PageCover};
use lemon_components::window::pressed_unhandled;
use lemon_theme::motion;
use lemon_theme::surface::sheet;
use lemon_theme::tokens::GUTTER;
use lemon_theme::window_chrome::drag_region;

const KEPT_CHATS: usize = 8;
const KEPT_GUILDS: usize = 2;

struct ActiveMainView(WeakEntity<MainView>);

impl Global for ActiveMainView {}

pub struct MainView {
    session: Session,
    sends: Entity<SendQueue>,
    me: Author,
    limits: AccountLimits,
    gateway: Gateway,
    servers: Entity<GuildRail>,
    channels: Entity<ChannelList>,
    dock: Entity<Dock>,
    juice: Option<Entity<LemonJuice>>,
    flood: Option<(Entity<LemonFlood>, Subscription)>,
    voice: Entity<VoiceMembers>,
    directory: Entity<MemberDirectory>,
    friends: Entity<Friends>,
    opening_dm: Option<(UserId, Task<()>)>,
    friends_pane: Option<(Entity<FriendsPane>, Subscription)>,
    ready_roles: HashMap<GuildId, Vec<GuildRole>>,
    guild: Option<GuildSelected>,
    emotes: Option<Entity<GuildEmotes>>,
    roles: Option<Entity<GuildRoles>>,
    pane: Option<Pane>,
    members: Option<GuildMembers>,
    member_drawer: Entity<MemberDrawer>,
    members_open: bool,
    overlay: Option<OpenOverlay>,
    leaving: Leaving,
    page_cover: Option<PageCover>,
    active_profile: Option<(Entity<ProfileCard>, UserId, Bounds<Pixels>)>,
    suppressed_profile: Option<(UserId, Bounds<Pixels>, Instant)>,
    active_picker: Option<(Entity<EmojiPicker>, Bounds<Pixels>)>,
    suppressed_picker: Option<(Bounds<Pixels>, Instant)>,
    screening: Option<Screening>,
    sign_out: Entity<SignOutButton>,
    call: Option<Call>,
    images: Entity<ImageLru>,
    chats: Remembered<ChannelId, OpenChat>,
    guilds: Remembered<GuildId, KeptGuild>,
    lookahead: Lookahead,
    aim: Intent<Aim>,
    last_channels: HashMap<GuildId, ChannelId>,
    _live: Task<()>,
    _subscriptions: [Subscription; 22],
    emoji_permissions_changed: Option<Subscription>,
}

enum Pane {
    Chat(OpenChat),
    Voice,
    Lobby(Entity<VoiceLobby>),
    Friends,
}

struct OpenChat {
    view: Entity<ChannelView>,
    _subscriptions: [Subscription; 6],
}

struct KeptGuild {
    roles: Entity<GuildRoles>,
    members: Option<GuildMembers>,
}

impl MainView {
    pub fn new(
        auth: &Authenticated,
        sign_out: Entity<SignOutButton>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        emoji::set_cdn(auth.session.static_cdn(), cx);
        let me = Author::new(&auth.user, auth.session.media());
        cx.set_global(CurrentUser(me.id));
        cx.set_global(ActiveMainView(cx.weak_entity()));
        let mut lookahead = Lookahead::new(auth.session.clone());
        let last_chat = AppSettings::get(cx)
            .last_chat
            .as_ref()
            .filter(|last| last.instance == auth.session.instance() && last.user_id == me.id)
            .map(|last| (last.guild_id, last.channel_id));
        let preferred_guild = last_chat.as_ref().map(|(guild, _)| *guild);
        if let Some((guild, channel)) = &last_chat {
            drop(lookahead.tree(guild));
            drop(lookahead.newest(channel));
        }
        let servers = cx.new(|cx| GuildRail::new(auth.session.clone(), preferred_guild, cx));
        let voice = cx.new(|_| VoiceMembers::new(me.clone()));
        let directory = cx.new(|_| MemberDirectory::new(auth.session.media().clone()));
        let channels =
            cx.new(|cx| ChannelList::new(voice.clone(), auth.session.media().clone(), cx));
        let dock = cx.new(|cx| Dock::new(me.clone(), cx));
        let sends = cx.new(|_| SendQueue::new(auth.session.clone(), me.id));
        let friends = cx.new(|_| Friends::new(auth.session.clone()));
        Friends::share(&friends, cx);
        let subscriptions = [
            cx.subscribe_in(
                &channels,
                window,
                |this, _, _: &EmojiSettingsRequested, window, cx| {
                    this.open_community_settings(window, cx);
                },
            ),
            cx.subscribe(&directory, |this, _, MemberRolesUpdated(guild), cx| {
                if this.guild.as_ref().is_some_and(|open| open.id == *guild) {
                    this.sync_emote_menu(cx);
                }
            }),
            cx.observe(&friends, |this, _, cx| {
                this.channels
                    .update(cx, |channels, cx| channels.refresh_presences(cx));
            }),
            cx.subscribe(&sends, |this, _, event: &SendFinished, _| {
                if event.result.is_ok() {
                    this.lookahead.channel_changed(&event.channel);
                }
            }),
            cx.subscribe_in(
                &servers,
                window,
                |this, _, guild: &GuildSelected, window, cx| this.select_guild(guild, window, cx),
            ),
            cx.subscribe(&servers, |this, _, GuildChanged(guild), cx| {
                this.open_guild_changed(guild, cx);
            }),
            cx.subscribe_in(&servers, window, |this, _, _: &HomeSelected, window, cx| {
                this.show_home(window, cx);
            }),
            cx.subscribe_in(
                &channels,
                window,
                |this, _, _: &FriendsSelected, window, cx| {
                    this.remember_dm(None, cx);
                    this.show_friends(window, cx);
                },
            ),
            cx.subscribe_in(
                &channels,
                window,
                |this, channels, request: &CloseDmRequested, window, cx| {
                    channels.update(cx, |channels, cx| {
                        channels.close_dm(request, this.session.clone(), window, cx);
                    });
                },
            ),
            cx.subscribe(&servers, |this, _, pointing: &Pointing<GuildId>, cx| {
                this.point(Aim::Guild(pointing.at), pointing.entered, cx);
            }),
            cx.subscribe(&channels, |this, _, pointing: &Pointing<ChannelId>, cx| {
                this.point(Aim::Channel(pointing.at), pointing.entered, cx);
            }),
            cx.subscribe_in(
                &channels,
                window,
                |this, _, channel: &ChannelSelected, window, cx| this.open(channel, window, cx),
            ),
            cx.subscribe_in(
                &dock,
                window,
                |this, _, _: &SettingsRequested, window, cx| {
                    this.open_settings(Page::Profile, window, cx);
                },
            ),
            cx.observe_global_in::<SettingsDoor>(window, |this, window, cx| {
                if let Some(page) = SettingsDoor::page(cx) {
                    this.open_settings(page, window, cx);
                }
            }),
            cx.observe_global_in::<ShareDoor>(window, |this, window, cx| {
                if let Some(call) = ShareDoor::call(cx) {
                    this.pick_share(&call, window, cx);
                }
            }),
            cx.on_app_quit(|_, _| lemon_video::end_casts()),
            cx.subscribe(&dock, |this, _, _: &ShowCall, cx| this.show_call(cx)),
            cx.subscribe_in(&dock, window, Self::open_profile),
            cx.subscribe_in(&channels, window, Self::open_profile),
            cx.observe_global_in::<Theater>(window, |this, window, cx| {
                this.theater_changed(window, cx);
            }),
            cx.observe_global_in::<AppSettings>(window, Self::sync_juice),
            Self::paste_when_unfocused(window, cx),
        ];

        let (gateway, mut events) = Gateway::connect(&auth.session, RUNTIME.handle());
        let live = cx.spawn(async move |this, cx| {
            while let Some(event) = events.recv().await {
                if this
                    .update(cx, |this, cx| this.apply_live(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        });

        Self {
            session: auth.session.clone(),
            sends,
            limits: AccountLimits::new(auth.session.discovered_limits(), auth.user.traits.clone()),
            me,
            gateway,
            servers,
            channels,
            dock,
            juice: LemonJuice::wanted(cx).then(|| cx.new(|cx| LemonJuice::new(window, cx))),
            flood: None,
            voice,
            directory,
            friends,
            friends_pane: None,
            opening_dm: None,
            ready_roles: HashMap::new(),
            guild: None,
            emotes: None,
            roles: None,
            pane: None,
            members: None,
            member_drawer: cx.new(|_| MemberDrawer::new(false)),
            members_open: AppSettings::get(cx).members_open,
            overlay: None,
            leaving: Leaving::default(),
            page_cover: None,
            active_profile: None,
            suppressed_profile: None,
            active_picker: None,
            suppressed_picker: None,
            screening: None,
            sign_out,
            call: None,
            images: ImageLru::shared(cx),
            chats: Remembered::new(KEPT_CHATS),
            guilds: Remembered::new(KEPT_GUILDS),
            lookahead,
            aim: Intent::default(),
            last_channels: last_chat.into_iter().collect(),
            _live: live,
            _subscriptions: subscriptions,
            emoji_permissions_changed: None,
        }
    }

    fn paste_when_unfocused(window: &Window, cx: &mut Context<Self>) -> Subscription {
        let owner = window.window_handle();
        cx.observe_keystrokes(move |this, event, window, cx| {
            if !pressed_unhandled(&Paste, event, window, owner, cx)
                || this.overlay.is_some()
                || this.page_cover.is_some()
            {
                return;
            }
            if let Some(chat) = this.shown_chat() {
                chat.update(cx, |chat, cx| chat.paste(window, cx));
            }
        })
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let app_shown = self.app_shown(window, cx);
        let page: ElementId = match &self.pane {
            Some(Pane::Chat(OpenChat { view, .. })) => {
                ("page", view.entity_id().as_u64() as usize).into()
            }
            Some(Pane::Voice) => "page-call".into(),
            Some(Pane::Friends) => "page-friends".into(),
            Some(Pane::Lobby(lobby)) => ("page-lobby", lobby.entity_id().as_u64() as usize).into(),
            None => "page-empty".into(),
        };
        let page_shown = motion::presence(page, true, motion::QUICK, window, cx).unwrap_or(1.);
        let pane = match &self.pane {
            Some(Pane::Chat(OpenChat { view: chat, .. })) => {
                let name = chat.read(cx).name().clone();
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .child(self.chat_header(name, cx))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .child(div().flex_1().min_w_0().h_full().child(chat.clone()))
                            .child(self.member_drawer.clone()),
                    )
                    .into_any_element()
            }
            Some(Pane::Voice) => match &self.call {
                Some(call) => call.view.clone().into_any_element(),
                None => empty_pane(),
            },
            Some(Pane::Lobby(lobby)) => lobby.clone().into_any_element(),
            Some(Pane::Friends) => match &self.friends_pane {
                Some((friends, _)) => friends.clone().into_any_element(),
                None => empty_pane(),
            },
            None => empty_pane(),
        };
        let sidebar = div()
            .relative()
            .flex_none()
            .w(sidebar_resize::width(cx))
            .h_full()
            .on_drag_move(
                cx.listener(|_, event: &DragMoveEvent<SidebarDrag>, window, cx| {
                    cx.set_active_drag_cursor_style(CursorStyle::ResizeLeftRight, window);
                    if sidebar_resize::follow(event.event.position.x, event.bounds.left(), cx) {
                        cx.notify();
                    }
                }),
            )
            .child(
                sheet(cx)
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(div().flex_1().min_h_0().child(self.channels.clone()))
                    .child(div().p(px(GUTTER)).pt_0().child(self.dock.clone())),
            )
            .child(sidebar_resize::grip(cx));
        let navigation = div()
            .relative()
            .flex()
            .flex_none()
            .h_full()
            .children(self.juice.clone())
            .child(self.servers.clone())
            .child(sidebar);
        let content = sheet(cx)
            .relative()
            .flex_1()
            .min_w_0()
            .ml(px(GUTTER))
            .child(
                div()
                    .size_full()
                    .when(page_shown < 1., |page| page.opacity(page_shown))
                    .child(pane),
            );
        // `image_cache(...)` skips prepaint, which makes rebuilt rows flicker.
        let mut surface = div();
        surface.text_style().font_fallbacks = Some(lemon_theme::fonts::fallbacks());
        surface
            .image_cache(self.images.clone())
            .size_full()
            .relative()
            .child(
                div()
                    .relative()
                    .size_full()
                    .opacity(app_shown)
                    .when(app_shown <= 0., |app| app.invisible())
                    .child(
                        div()
                            .relative()
                            .flex()
                            .size_full()
                            .py(px(GUTTER))
                            .pr(px(GUTTER))
                            .child(navigation)
                            .child(content),
                    )
                    .children(self.call.as_ref().map(|call| call.pip.clone())),
            )
            .children(self.leaving.view())
            .children(self.overlay.as_ref().map(|overlay| overlay.view.clone()))
            .children(
                self.flood
                    .as_ref()
                    .map(|(flood, _)| deferred(flood.clone()).with_priority(2)),
            )
    }
}

fn empty_pane() -> AnyElement {
    drag_region(div().id("empty-pane"))
        .size_full()
        .into_any_element()
}
