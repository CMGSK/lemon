use gpui_kit::assets::IconName;
use gpui_kit::component::input::Paste;
use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::auth::sign_out_button::SignOutButton;
use crate::call::lobby::{LobbyChannel, VoiceLobby};
use crate::call::members::VoiceMembers;
use crate::call::panel::ShowCall;
use crate::call::view::VoiceView;
use crate::call::{CallEvent, VoiceCall};
use crate::channel_list::{
    ChannelList, ChannelSelected, CloseDmRequested, EmojiSettingsRequested, FriendsSelected,
};
use crate::chat::delete_confirm::DeleteConfirm;
use crate::chat::{
    Author, ChannelView, DeleteRequested, ImagePreview, LemonWish, MentionContext,
    ReactionPickRequested, SendFinished, SendQueue, Stage, Theater, Typed,
};
use crate::community_settings::{Access, Community, CommunitySettings, EmojiPage};
use crate::context_menu::CurrentUser;
use crate::emoji::picker::{EmojiPicker, Server};
use crate::emoji::server_emotes::GuildEmotes;
use crate::friends::{Friends, FriendsPane};
use crate::lemonade::flood::{Drained, LemonFlood};
use crate::lemonade::juice::LemonJuice;
use crate::media::image_lru::ImageLru;
use crate::media::image_preview::ImagePreviewOverlay;
use crate::media::video_overlay::VideoOverlay;
use crate::members::guild_roles::{ChannelPermissions, GuildRoles};
use crate::members::member_directory::MemberDirectory;
use crate::members::member_drawer::MemberDrawer;
use crate::members::member_list::{MemberListView, MemberRangesChanged};
use crate::members::profile_card::ProfileCard;
use crate::members::profile_trigger::{Gesture, ProfileRequested};
use crate::prefetch::lookahead::Lookahead;
use crate::prefetch::remembered::Remembered;
use crate::prefetch::{Intent, Pointing};
use crate::runtime::{RUNTIME, spawn_cancellable, spawn_request};
use crate::settings::overlay::{Page, ProfileSource, SettingsDoor, SettingsOverlay};
use crate::settings::{AppSettings, LastChat};
use crate::shell::dock::{Dock, SettingsRequested};
use crate::shell::guild_rail::{GuildChanged, GuildRail, GuildSelected, HomeSelected};
use crate::shell::sidebar_resize::{self, SidebarDrag};
use crate::stream::pip::{ExpandPip, StreamPip};
use fluxer_client::{Authenticated, Gateway, GatewayEvent, MessageEvent, Session};
use fluxer_model::{
    AccountLimits, Channel, ChannelChange, ChannelId, ChannelKind, GuildId, GuildRole, Permissions,
    ReactionEmoji, RelationshipKind, RoleChange, UserId,
};
use lemon_components::emoji;
use lemon_components::overlay::OverlayCloseRequested;
use lemon_components::overlay::{PageCover, PageCovered};
use lemon_components::pane::{PaneHeader, tool_button};
use lemon_components::window::pressed_unhandled;
use lemon_state::Presence;
use lemon_theme::motion;
use lemon_theme::surface::{Tip as _, sheet};
use lemon_theme::tokens::GUTTER;
use lemon_theme::window_chrome::drag_region;

/// How many chats and guilds left behind are kept, to come back to as they
/// were left.
const KEPT_CHATS: usize = 8;
const KEPT_GUILDS: usize = 2;
/// Lemons that tumble into a fresh pile once the juice drains.
const WELCOME_LEMONS: usize = 8;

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
    /// The call and user card under the sidebar.
    dock: Entity<Dock>,
    /// Lemon mode's pile behind the rail and channels, fed by typing.
    juice: Option<Entity<LemonJuice>>,
    /// The juice or lemonade pouring Lemon mode in or out, over everything.
    flood: Option<(Entity<LemonFlood>, Subscription)>,
    voice: Entity<VoiceMembers>,
    directory: Entity<MemberDirectory>,
    /// Friends and requests, kept live by the gateway.
    friends: Entity<Friends>,
    opening_dm: Option<(UserId, Task<()>)>,
    /// Made the first time Home shows friends.
    friends_pane: Option<(Entity<FriendsPane>, Subscription)>,
    /// Guild role snapshots received in `READY`/`GUILD_CREATE` before the guild
    /// was opened, so selecting a guild has roles immediately without HTTP.
    ready_roles: HashMap<GuildId, Vec<GuildRole>>,
    guild: Option<GuildSelected>,
    emotes: Option<Entity<GuildEmotes>>,
    roles: Option<Entity<GuildRoles>>,
    pane: Option<Pane>,
    members: Option<GuildMembers>,
    member_drawer: Entity<MemberDrawer>,
    members_open: bool,
    overlay: Option<OpenOverlay>,
    /// Hides the app while a page such as settings takes the window.
    page_cover: Option<PageCover>,
    /// Tracks an open profile card so clicking its trigger closes it cleanly.
    active_profile: Option<(Entity<ProfileCard>, UserId, Bounds<Pixels>)>,
    /// Suppresses the mouse-up click that immediately follows a trigger
    /// mouse-down dismissal so clicking the same avatar toggles closed.
    suppressed_profile: Option<(UserId, Bounds<Pixels>, Instant)>,
    /// The open emoji picker and what opened it, and the same suppression as
    /// the profile card's, so its trigger toggles it.
    active_picker: Option<(Entity<EmojiPicker>, Bounds<Pixels>)>,
    suppressed_picker: Option<(Bounds<Pixels>, Instant)>,
    /// The clip shown fullscreen, in the overlay.
    screening: Option<Screening>,
    sign_out: Entity<SignOutButton>,
    /// Outlives switching to a chat or another guild. Dropping it leaves.
    call: Option<Call>,
    images: Entity<ImageLru>,
    chats: Remembered<ChannelId, OpenChat>,
    guilds: Remembered<GuildId, KeptGuild>,
    lookahead: Lookahead,
    aim: Intent<Aim>,
    /// The text channel last open in each guild, reopened when it is selected
    /// again. Starts with the chat open when the app last closed.
    last_channels: HashMap<GuildId, ChannelId>,
    _live: Task<()>,
    _subscriptions: [Subscription; 19],
    emoji_permissions_changed: Option<Subscription>,
}

enum Pane {
    Chat(OpenChat),
    /// Shows the call.
    Voice,
    /// A voice channel we are not in, kept open after leaving its call.
    Lobby(Entity<VoiceLobby>),
    /// Friends, from Home.
    Friends,
}

struct OpenChat {
    view: Entity<ChannelView>,
    _subscriptions: [Subscription; 6],
}

/// What a guild left behind keeps, or one pointed at starts on.
struct KeptGuild {
    roles: Entity<GuildRoles>,
    members: Option<GuildMembers>,
}

/// What the pointer can head for that is worth fetching ahead.
#[derive(Clone, PartialEq)]
enum Aim {
    Channel(ChannelId),
    Guild(GuildId),
    Profile(UserId),
}

struct OpenOverlay {
    view: AnyView,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    _closed: Subscription,
}

struct Screening {
    stage: Stage,
    /// Whether showing it made the window fullscreen, to undo on leaving.
    made_fullscreen: bool,
}

struct Call {
    _refresh_limits: Option<Task<()>>,
    guild: GuildId,
    channel_bitrate: Option<i64>,
    call: Entity<VoiceCall>,
    view: Entity<VoiceView>,
    pip: Entity<StreamPip>,
    /// Loads the name and bitrate of the channel a moderator moved us to.
    _moved: Option<Task<()>>,
    _left: Subscription,
    _expand_pip: Subscription,
}

struct GuildMembers {
    view: Entity<MemberListView>,
    _subscriptions: [Subscription; 2],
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
        // Warm the last opened server's channels and messages in parallel with
        // the guild list so reopening lands straight in the chat.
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
                this.open_guild_changed(guild, cx)
            }),
            cx.subscribe_in(&servers, window, |this, _, _: &HomeSelected, window, cx| {
                this.show_home(window, cx)
            }),
            cx.subscribe_in(
                &channels,
                window,
                |this, _, _: &FriendsSelected, window, cx| this.show_friends(window, cx),
            ),
            cx.subscribe_in(
                &channels,
                window,
                |this, channels, request: &CloseDmRequested, window, cx| {
                    channels.update(cx, |channels, cx| {
                        channels.close_dm(request, this.session.clone(), window, cx)
                    });
                },
            ),
            cx.subscribe(&servers, |this, _, pointing: &Pointing<GuildId>, cx| {
                this.point(Aim::Guild(pointing.at), pointing.entered, cx)
            }),
            cx.subscribe(&channels, |this, _, pointing: &Pointing<ChannelId>, cx| {
                this.point(Aim::Channel(pointing.at), pointing.entered, cx)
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
                    this.open_settings(Page::Profile, window, cx)
                },
            ),
            cx.observe_global_in::<SettingsDoor>(window, |this, window, cx| {
                if let Some(page) = SettingsDoor::page(cx) {
                    this.open_settings(page, window, cx);
                }
            }),
            cx.subscribe(&dock, |this, _, _: &ShowCall, cx| this.show_call(cx)),
            cx.subscribe_in(&dock, window, Self::open_profile),
            cx.subscribe_in(&channels, window, Self::open_profile),
            cx.observe_global_in::<Theater>(window, |this, window, cx| {
                this.theater_changed(window, cx)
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
            page_cover: None,
            active_profile: None,
            suppressed_profile: None,
            active_picker: None,
            suppressed_picker: None,
            screening: None,
            sign_out,
            call: None,
            images: ImageLru::new(cx),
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

    /// Keeps the lemon pile while Lemon mode is on, and only then.
    fn sync_juice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lemon = LemonJuice::wanted(cx);
        if lemon != self.juice.is_some() {
            self.juice = lemon.then(|| cx.new(|cx| LemonJuice::new(window, cx)));
            cx.notify();
        }
    }

    /// Pours Lemon mode in or out, unless a flood is already pouring. Coming
    /// in, a handful of lemons tumble into the new pile once it drains.
    fn pour(&mut self, wish: &LemonWish, window: &mut Window, cx: &mut Context<Self>) {
        if self.flood.is_some() {
            return;
        }
        let lemon = wish.lemon;
        let flood = cx.new(|cx| LemonFlood::new(lemon, window, cx));
        let drained = cx.subscribe(&flood, move |this, _, _: &Drained, cx| {
            this.flood = None;
            if lemon {
                for _ in 0..WELCOME_LEMONS {
                    this.drop_lemon(cx);
                }
            }
            cx.notify();
        });
        self.flood = Some((flood, drained));
        cx.notify();
    }

    fn drop_lemon(&mut self, cx: &mut Context<Self>) {
        if let Some(juice) = &self.juice {
            juice.update(cx, |juice, cx| juice.drop_lemon(cx));
        }
    }

    fn select_guild(&mut self, guild: &GuildSelected, window: &mut Window, cx: &mut Context<Self>) {
        self.opening_dm = None;
        self.gateway.focus_guild(guild.id);
        self.limits.know_guild_features(&guild.id, &guild.features);
        self.set_pane(None, cx);
        self.hide_members(cx);
        if let (Some(left), Some(roles)) = (self.guild.take(), self.roles.take()) {
            let members = self.members.take();
            self.guilds.keep(left.id, KeptGuild { roles, members });
        }
        let kept = self.guilds.take(&guild.id);
        let roles = match &kept {
            Some(kept) => kept.roles.clone(),
            None => {
                let seeded = self.ready_roles.remove(&guild.id);
                cx.new(|cx| {
                    let mut roles = GuildRoles::new(self.session.clone(), guild.id);
                    if let Some(seeded) = seeded {
                        roles.seed(seeded, cx);
                    }
                    roles
                })
            }
        };
        let members = match kept.and_then(|kept| kept.members) {
            Some(members) => members,
            None => self.guild_members(&guild.id, roles.clone(), window, cx),
        };
        let member_view = members.view.clone();
        self.members = Some(members);
        self.member_drawer.update(cx, |drawer, cx| {
            drawer.set_view(Some(member_view), cx);
            drawer.set_open(false, true, cx);
        });
        self.emoji_permissions_changed =
            Some(cx.observe(&roles, |this, _, cx| this.sync_emote_menu(cx)));
        self.roles = Some(roles);
        self.guild = Some(guild.clone());
        self.sync_emote_menu(cx);
        self.emotes =
            Some(cx.new(|cx| GuildEmotes::new(guild.id, self.session.clone(), window, cx)));
        let restore = self.last_channels.get(&guild.id).cloned();
        let (tree, stale) = self.lookahead.tree(&guild.id);
        self.channels.update(cx, |channels, cx| {
            channels.show_guild(guild, tree, stale, restore, cx)
        });
        cx.notify();
    }

    fn open_guild_changed(&mut self, guild: &GuildSelected, cx: &mut Context<Self>) {
        self.guild = Some(guild.clone());
        self.channels
            .update(cx, |channels, cx| channels.guild_changed(guild, cx));
        self.sync_emote_menu(cx);
        cx.notify();
    }

    /// Leaves the open guild for Home, which opens on friends.
    fn show_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.enter_home(None, cx);
        self.show_friends(window, cx);
    }

    fn enter_home(&mut self, dm: Option<ChannelId>, cx: &mut Context<Self>) {
        self.servers.update(cx, |rail, cx| rail.mark_home(cx));
        self.emotes = None;
        self.emoji_permissions_changed = None;
        self.hide_members(cx);
        if let (Some(left), Some(roles)) = (self.guild.take(), self.roles.take()) {
            let members = self.members.take();
            self.guilds.keep(left.id, KeptGuild { roles, members });
        }
        self.member_drawer.update(cx, |drawer, cx| {
            drawer.set_view(None, cx);
            drawer.set_open(false, true, cx);
        });
        self.channels.update(cx, |channels, cx| {
            channels.show_home(cx);
            channels.set_selected(dm, cx);
        });
    }

    fn show_friends(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.opening_dm = None;
        self.channels
            .update(cx, |channels, cx| channels.set_selected(None, cx));
        self.friends
            .update(cx, |friends, cx| friends.load(window, cx));
        if self.friends_pane.is_none() {
            let friends = self.friends.clone();
            let pane = cx.new(|cx| FriendsPane::new(friends, window, cx));
            let profile = cx.subscribe_in(&pane, window, Self::open_profile);
            self.friends_pane = Some((pane, profile));
        }
        self.set_pane(Some(Pane::Friends), cx);
        cx.notify();
    }

    pub(crate) fn message_action(user: &UserId, cx: &App) -> Option<crate::widgets::ClickHandler> {
        let view = cx.try_global::<ActiveMainView>()?.0.clone();
        let friends = Friends::shared(cx)?;
        if CurrentUser::is_me(user, cx)
            || friends.read(cx).kind(user) == Some(RelationshipKind::Other)
        {
            return None;
        }
        let user = *user;
        Some(Box::new(move |_, window, cx| {
            view.update(cx, |this, cx| this.open_dm(&user, window, cx))
                .ok();
        }))
    }

    fn open_dm(&mut self, user: &UserId, window: &mut Window, cx: &mut Context<Self>) {
        if self.friends.read(cx).kind(user) == Some(RelationshipKind::Other) {
            return;
        }
        if self
            .active_profile
            .as_ref()
            .is_some_and(|(_, id, _)| id == user)
        {
            self.close_overlay(window, cx);
        }
        if let Some(channel) = self.channels.read(cx).direct_message_with(user) {
            self.open(&channel, window, cx);
            return;
        }
        if self
            .opening_dm
            .as_ref()
            .is_some_and(|(pending, _)| pending == user)
        {
            return;
        }
        let (session, recipient) = (self.session.clone(), *user);
        let task = spawn_request(
            window,
            cx,
            async move { session.open_direct_message(&recipient).await },
            |this, result, window, cx| {
                this.opening_dm = None;
                let failure = match result {
                    Ok(channel) if channel.dm_recipient().is_some() => {
                        let selection = ChannelSelected::from(&channel);
                        this.channels
                            .update(cx, |channels, cx| channels.upsert_dm(channel, cx));
                        this.open(&selection, window, cx);
                        return;
                    }
                    Ok(_) => "The server returned a direct message without a recipient.".into(),
                    Err(error) => format!("Couldn't open direct message: {error}"),
                };
                window.push_notification(Notification::error(failure), cx);
            },
        );
        self.opening_dm = Some((*user, task));
    }

    /// Fetches what the pointer settles on, so opening it finds it in.
    fn point(&mut self, aim: Aim, entered: bool, cx: &mut Context<Self>) {
        let pointing = Pointing { at: aim, entered };
        self.aim
            .follow(&pointing, cx, |this, aim, cx| this.fetch_ahead(aim, cx));
    }

    fn fetch_ahead(&mut self, aim: Aim, cx: &mut Context<Self>) {
        match aim {
            Aim::Channel(channel) => {
                drop(self.lookahead.newest(&channel));
            }
            Aim::Guild(guild) => {
                drop(self.lookahead.tree(&guild));
                if self.guild.as_ref().is_some_and(|open| open.id == guild) {
                    return;
                }
                let roles = match self.guilds.get(&guild) {
                    Some(kept) => kept.roles.clone(),
                    None => {
                        let seeded = self.ready_roles.remove(&guild);
                        let roles = cx.new(|cx| {
                            let mut roles = GuildRoles::new(self.session.clone(), guild);
                            if let Some(seeded) = seeded {
                                roles.seed(seeded, cx);
                            }
                            roles
                        });
                        let kept = KeptGuild {
                            roles: roles.clone(),
                            members: None,
                        };
                        self.guilds.keep(guild, kept);
                        roles
                    }
                };
                roles.update(cx, |roles, cx| roles.load(cx));
            }
            Aim::Profile(user) => {
                let guild = self.guild.as_ref().map(|guild| &guild.id);
                drop(self.lookahead.profile(guild, &user));
            }
        }
    }

    /// Keeps a chat it replaces, to show again as it was left, and hands the
    /// live call stream smoothly between `VoiceView` and Picture-in-Picture.
    fn set_pane(&mut self, pane: Option<Pane>, cx: &mut Context<Self>) {
        let was_voice = matches!(self.pane, Some(Pane::Voice));
        let now_voice = matches!(pane, Some(Pane::Voice));
        let now_chat = matches!(pane, Some(Pane::Chat(_)));
        if let Some(Pane::Chat(chat)) = std::mem::replace(&mut self.pane, pane) {
            let id = *chat.view.read(cx).channel_id();
            self.chats.keep(id, chat);
            // Preserve the existing draft capacity even when dropping idle chats.
            self.chats
                .retain_recent(2, |chat| chat.view.read(cx).has_draft(cx));
        }
        if let Some(call) = &self.call {
            if now_voice && !was_voice {
                let video = call.pip.update(cx, |pip, cx| pip.deactivate(cx));
                call.view.update(cx, |view, cx| view.give_video(video, cx));
            } else if !now_voice && was_voice {
                let video = call.view.update(cx, |view, _| view.take_video());
                call.pip.update(cx, |pip, cx| pip.activate(video, cx));
            }
        }
        let open_drawer = now_chat && self.members_open && self.members.is_some();
        self.member_drawer
            .update(cx, |drawer, cx| drawer.set_open(open_drawer, true, cx));
    }

    /// Pastes into the shown chat's composer on the Paste shortcut while
    /// nothing focused takes it, so pasting needs no click in the input first.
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

    fn shown_chat(&self) -> Option<&Entity<ChannelView>> {
        match &self.pane {
            Some(Pane::Chat(chat)) => Some(&chat.view),
            _ => None,
        }
    }

    /// The chat of `channel`, on screen or kept to go back to.
    fn known_chat(&self, channel: &ChannelId, cx: &App) -> Option<&Entity<ChannelView>> {
        self.shown_chat()
            .filter(|chat| chat.read(cx).channel_id() == channel)
            .or_else(|| self.chats.get(channel).map(|chat| &chat.view))
    }

    fn open_chat(
        &mut self,
        channel: &ChannelSelected,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> OpenChat {
        let newest = self.lookahead.newest(&channel.id);
        if let Some(chat) = self.chats.take(&channel.id) {
            chat.view.update(cx, |chat, cx| {
                chat.channel_changed(channel, cx);
                chat.set_emotes(self.emotes.clone(), cx);
                chat.catch_up(newest, cx);
            });
            return chat;
        }
        let (sends, me) = (self.sends.clone(), self.me.clone());
        let limits = self
            .limits
            .attachments(self.guild.as_ref().map(|guild| &guild.id));
        let mentions = self
            .guild
            .as_ref()
            .zip(self.roles.clone())
            .map(|(guild, roles)| MentionContext {
                permissions: ChannelPermissions {
                    guild: guild.id,
                    me: self.me.id,
                    owner_id: guild.owner_id,
                    guild_permissions: guild.permissions,
                    overwrites: channel.overwrites.clone(),
                    roles,
                    directory: self.directory.clone(),
                },
                search: self.gateway.member_search(guild.id),
            });
        let view = cx.new(|cx| {
            let mut view = ChannelView::new(sends, me, channel, limits, newest, window, cx);
            view.set_emotes(self.emotes.clone(), cx);
            match mentions {
                Some(mentions) => view.in_guild(mentions, cx),
                None => view,
            }
        });
        let subscriptions = [
            cx.subscribe_in(&view, window, Self::open_image_preview),
            cx.subscribe_in(&view, window, Self::open_profile),
            cx.subscribe_in(&view, window, Self::open_reaction_picker),
            cx.subscribe_in(&view, window, Self::confirm_delete),
            cx.subscribe(&view, |this, _, _: &Typed, cx| this.drop_lemon(cx)),
            cx.subscribe_in(&view, window, |this, _, wish: &LemonWish, window, cx| {
                this.pour(wish, window, cx)
            }),
        ];
        OpenChat {
            view,
            _subscriptions: subscriptions,
        }
    }

    fn open(&mut self, channel: &ChannelSelected, window: &mut Window, cx: &mut Context<Self>) {
        self.opening_dm = None;
        if channel.kind == ChannelKind::DirectMessage {
            self.enter_home(Some(channel.id), cx);
        }
        if channel.kind != ChannelKind::Voice {
            let shown = self
                .shown_chat()
                .is_some_and(|chat| chat.read(cx).channel_id() == &channel.id);
            if !shown {
                let chat = self.open_chat(channel, window, cx);
                self.set_pane(Some(Pane::Chat(chat)), cx);
            }
            if let Some(guild) = &self.guild {
                self.last_channels.insert(guild.id, channel.id);
                let current = LastChat {
                    instance: self.session.instance().to_owned(),
                    user_id: self.me.id,
                    guild_id: guild.id,
                    channel_id: channel.id,
                };
                if AppSettings::get(cx).last_chat.as_ref() != Some(&current) {
                    AppSettings::update(cx, |settings| settings.last_chat = Some(current));
                }
            }
            if self.members_open {
                self.show_members(cx);
            }
            cx.notify();
            return;
        }
        let channel = LobbyChannel {
            id: channel.id,
            name: channel.name.clone(),
            bitrate: channel.bitrate,
        };
        self.join(channel, window, cx);
    }

    /// Joins the voice `channel`, unless already in it, and shows the call.
    fn join(&mut self, channel: LobbyChannel, window: &mut Window, cx: &mut Context<Self>) {
        // A second view of the joined channel would rejoin it, and the old
        // view's leave, sent on release, would then disconnect both.
        let joined = self
            .call
            .as_ref()
            .is_some_and(|call| call.call.read(cx).channel_id() == &channel.id);
        if !joined {
            let Some(guild) = self.guild.as_ref().map(|guild| guild.id) else {
                return;
            };
            let (gateway, session) = (&self.gateway, self.session.clone());
            let LobbyChannel { id, name, bitrate } = channel;
            let limits = self.limits.for_call(&guild, bitrate);
            let call = cx.new(|cx| VoiceCall::new(gateway, session, guild, id, name, limits, cx));
            let voice = self.voice.clone();
            let view = cx.new(|cx| VoiceView::new(call.clone(), voice.clone(), window, cx));
            let pip = cx.new(|cx| StreamPip::new(call.clone(), voice, cx));
            let expand_pip = cx.subscribe(&pip, |this, _, _: &ExpandPip, cx| this.show_call(cx));
            let left = cx.subscribe(&call, |this, _, CallEvent::Left, cx| this.leave(cx));
            // Joining moves the gateway's voice state first, so the old
            // call's leave no longer matches and is ignored.
            let call = Call {
                _refresh_limits: self
                    .session
                    .self_hosted()
                    .then(|| self.watch_instance_limits(cx)),
                guild,
                channel_bitrate: bitrate,
                call,
                view,
                pip,
                _moved: None,
                _left: left,
                _expand_pip: expand_pip,
            };
            self.replace_call(Some(call), cx);
        }
        self.show_call(cx);
    }

    /// Shows the joined call in the content sheet.
    fn show_call(&mut self, cx: &mut Context<Self>) {
        let Some(call_channel) = self
            .call
            .as_ref()
            .map(|call| *call.call.read(cx).channel_id())
        else {
            return;
        };
        self.opening_dm = None;
        if self.members_open && self.shown_chat().is_some() {
            self.hide_members(cx);
        }
        self.set_pane(Some(Pane::Voice), cx);
        self.channels.update(cx, |channels, cx| {
            channels.set_selected(self.guild.as_ref().map(|_| call_channel), cx)
        });
        cx.notify();
    }

    /// Leaving the call on screen keeps its channel open, ready to join again.
    fn leave(&mut self, cx: &mut Context<Self>) {
        let left = self
            .call
            .as_ref()
            .filter(|_| matches!(self.pane, Some(Pane::Voice)))
            .map(|call| {
                let voice = call.call.read(cx);
                LobbyChannel {
                    id: *voice.channel_id(),
                    name: voice.name().clone(),
                    bitrate: call.channel_bitrate,
                }
            });
        self.replace_call(None, cx);
        if let Some(channel) = left {
            let (voice, this) = (self.voice.clone(), cx.weak_entity());
            let on_join = Rc::new(
                move |channel: &LobbyChannel, window: &mut Window, cx: &mut App| {
                    let channel = channel.clone();
                    this.update(cx, |this, cx| this.join(channel, window, cx))
                        .ok();
                },
            );
            let lobby = cx.new(|cx| VoiceLobby::new(channel, voice, on_join, cx));
            self.set_pane(Some(Pane::Lobby(lobby)), cx);
        }
        cx.notify();
    }

    /// The call reconnects once the new channel's voice server answers, and
    /// takes its name and bitrate once they load.
    fn call_moved(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        let Some(call) = &mut self.call else {
            return;
        };
        call.call.update(cx, |call, cx| call.moved(channel, cx));
        if self.guild.is_some() && matches!(self.pane, Some(Pane::Voice)) {
            self.channels
                .update(cx, |channels, cx| channels.set_selected(Some(channel), cx));
        }
        let (session, guild) = (self.session.clone(), call.guild);
        call._moved = Some(cx.spawn(async move |this, cx| {
            let loaded = spawn_cancellable(async move { session.channels(&guild).await }).await;
            let Ok(Ok(tree)) = loaded else {
                return;
            };
            let Some(found) = tree.find(&channel) else {
                return;
            };
            let name = SharedString::from(found.name.clone().unwrap_or_default());
            let bitrate = found.bitrate;
            this.update(cx, |this, cx| {
                let Some(call) = &mut this.call else {
                    return;
                };
                call.channel_bitrate = bitrate;
                call.call.update(cx, |call, cx| call.rename(name, cx));
                this.refresh_call_limits(cx);
            })
            .ok();
        }));
    }

    fn replace_call(&mut self, call: Option<Call>, cx: &mut Context<Self>) {
        let entity = call.as_ref().map(|call| call.call.clone());
        // A call is always joined in the server open at the time.
        let guild = self
            .guild
            .as_ref()
            .map(|guild| guild.name.clone())
            .unwrap_or_default();
        self.call = call;
        self.dock.update(cx, |dock, cx| {
            dock.set_call(entity.clone().map(|call| (call, guild)), cx)
        });
        self.channels
            .update(cx, |channels, cx| channels.set_call(entity, cx));
    }

    /// Like Fluxer, re-reads a self-hosted instance's rules every five
    /// minutes, here while in voice, so an admin can change the ceiling
    /// mid-call. A failed refresh keeps the last successful rules.
    fn watch_instance_limits(&self, cx: &mut Context<Self>) -> Task<()> {
        let session = self.session.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let session = session.clone();
                let result = spawn_cancellable(async move { session.refresh_limits().await }).await;
                if let Ok(Ok(limits)) = result
                    && this
                        .update(cx, |this, cx| {
                            this.limits.set_rules(limits);
                            this.refresh_call_limits(cx);
                        })
                        .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_secs(300))
                    .await;
            }
        })
    }

    fn refresh_call_limits(&self, cx: &mut Context<Self>) {
        if let Some(call) = &self.call {
            let limits = self.limits.for_call(&call.guild, call.channel_bitrate);
            call.call.update(cx, |call, cx| call.set_limits(limits, cx));
        }
    }

    fn guild_features_changed(
        &mut self,
        guild: GuildId,
        features: Option<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(features) = features {
            let in_call = self.call.as_ref().is_some_and(|call| call.guild == guild);
            self.limits.set_guild_features(guild, features);
            if in_call {
                self.refresh_call_limits(cx);
            }
        }
    }

    /// Fetches what the open chat and server missed while no session was live.
    /// The others catch up when they are shown again.
    fn catch_up(&mut self, cx: &mut Context<Self>) {
        self.servers.update(cx, |rail, cx| rail.catch_up(cx));
        self.lookahead.outdate_trees();
        if let Some(guild) = &self.guild {
            let (tree, _) = self.lookahead.tree(&guild.id);
            self.channels
                .update(cx, |channels, cx| channels.load_channels(tree, cx));
        }
        self.lookahead.forget_pages();
        if let Some(chat) = self.shown_chat().cloned() {
            let newest = self.lookahead.newest(chat.read(cx).channel_id());
            chat.update(cx, |chat, cx| chat.catch_up(newest, cx));
        }
    }

    fn guild_channels_changed(
        &mut self,
        guild: &GuildId,
        change: &ChannelChange,
        cx: &mut Context<Self>,
    ) {
        self.lookahead.guild_channels_changed(guild, change);
        self.channels.update(cx, |channels, cx| {
            channels.channels_changed(guild, change, cx)
        });
        match change {
            ChannelChange::Upserted(channels) => {
                for channel in channels {
                    self.channel_changed(channel, cx);
                }
            }
            ChannelChange::Removed(channel) => self.channel_removed(guild, channel, cx),
        }
    }

    fn guild_roles_changed(
        &mut self,
        guild: &GuildId,
        change: &RoleChange,
        cx: &mut Context<Self>,
    ) {
        let open = self.guild.as_ref().is_some_and(|open| open.id == *guild);
        let roles = if open {
            self.roles.as_ref()
        } else {
            self.guilds.get(guild).map(|kept| &kept.roles)
        };
        if let Some(roles) = roles {
            roles.update(cx, |roles, cx| roles.change(change, cx));
        } else if let Some(ready) = self.ready_roles.get_mut(guild) {
            change.apply(ready);
        }
    }

    /// Whatever shows `channel` takes on its new name, bitrate and permissions.
    fn channel_changed(&mut self, channel: &Channel, cx: &mut Context<Self>) {
        let changed = ChannelSelected::from(channel);
        if let Some(chat) = self.known_chat(&changed.id, cx).cloned() {
            chat.update(cx, |chat, cx| chat.channel_changed(&changed, cx));
            cx.notify();
        }
        if let Some(Pane::Lobby(lobby)) = &self.pane
            && *lobby.read(cx).channel_id() == changed.id
        {
            let channel = LobbyChannel {
                id: changed.id,
                name: changed.name.clone(),
                bitrate: changed.bitrate,
            };
            lobby.update(cx, |lobby, cx| lobby.channel_changed(channel, cx));
        }
        if let Some(call) = &mut self.call
            && *call.call.read(cx).channel_id() == changed.id
        {
            call.channel_bitrate = changed.bitrate;
            call.call
                .update(cx, |call, cx| call.rename(changed.name, cx));
            self.refresh_call_limits(cx);
        }
    }

    /// Closes the chat or lobby of a channel that is gone. A call ends when the
    /// server ends it.
    fn channel_removed(&mut self, guild: &GuildId, channel: &ChannelId, cx: &mut Context<Self>) {
        if self.last_channels.get(guild) == Some(channel) {
            self.last_channels.remove(guild);
        }
        let shown = match &self.pane {
            Some(Pane::Chat(chat)) => chat.view.read(cx).channel_id() == channel,
            Some(Pane::Lobby(lobby)) => lobby.read(cx).channel_id() == channel,
            _ => false,
        };
        if shown {
            self.hide_members(cx);
            self.set_pane(None, cx);
            self.channels
                .update(cx, |channels, cx| channels.set_selected(None, cx));
            cx.notify();
        }
        self.chats.take(channel);
    }

    fn apply_live(&mut self, event: GatewayEvent, cx: &mut Context<Self>) {
        match event {
            GatewayEvent::SessionStarted => self.catch_up(cx),
            GatewayEvent::UserTraits(user) => {
                if user.id == self.me.id
                    && let Some(traits) = user.traits
                {
                    self.limits.set_traits(traits);
                    self.refresh_call_limits(cx);
                }
            }
            GatewayEvent::GuildFeatures(guild) => {
                self.servers.update(cx, |rail, cx| rail.refresh(cx));
                self.guild_features_changed(guild.id, guild.features, cx)
            }
            GatewayEvent::GuildRemoved(guild) => {
                self.servers.update(cx, |rail, cx| rail.remove(&guild, cx));
            }
            GatewayEvent::GuildEmojis(update) => {
                if let Some(emotes) = &self.emotes
                    && emotes.read(cx).id == update.guild_id
                {
                    emotes.update(cx, |emotes, cx| emotes.replace_live(update.emojis, cx));
                }
            }
            GatewayEvent::Message(event) => {
                if let MessageEvent::Created(message) = &event {
                    self.channels.update(cx, |channels, cx| {
                        channels.dm_activity(&message.channel_id, &message.id, cx);
                    });
                }
                self.sends.update(cx, |sends, _| sends.apply_live(&event));
                let channel = *event.channel_id();
                self.lookahead.channel_changed(&channel);
                if let Some(chat) = self.known_chat(&channel, cx).cloned() {
                    chat.update(cx, |chat, cx| chat.apply_live(event, cx));
                }
            }
            GatewayEvent::SocialReady(ready) => {
                if let Some(snapshot) = ready.private_channels {
                    self.channels
                        .update(cx, |channels, cx| channels.sync_dms(snapshot, cx));
                }
                self.friends.update(cx, |friends, cx| {
                    if let Some(relationships) = ready.relationships {
                        friends.replace(relationships, ready.users, cx);
                    }
                    friends.replace_presences(ready.presences, cx);
                });
            }
            GatewayEvent::PrivateChannelChanged(channel) => {
                self.channels
                    .update(cx, |channels, cx| channels.upsert_dm(channel, cx));
            }
            GatewayEvent::PrivateChannelRemoved(id) => {
                self.channels
                    .update(cx, |channels, cx| channels.remove_dm(&id, cx));
            }
            GatewayEvent::GuildChannels(guild, change) => {
                self.guild_channels_changed(&guild, &change, cx)
            }
            GatewayEvent::GuildRoles(guild, change) => {
                self.guild_roles_changed(&guild, &change, cx)
            }
            GatewayEvent::GuildMember(guild, member) => {
                self.directory
                    .update(cx, |dir, cx| dir.ingest_member(&guild, &member, cx));
                if member.user.id == self.me.id {
                    self.sync_emote_menu(cx);
                }
            }
            GatewayEvent::RelationshipChanged(relationship) => {
                self.friends.update(cx, |friends, cx| {
                    friends.relationship_changed(relationship, cx)
                })
            }
            GatewayEvent::RelationshipRemoved(user) => self
                .friends
                .update(cx, |friends, cx| friends.relationship_removed(user, cx)),
            GatewayEvent::PresencesChanged(presences) => self
                .friends
                .update(cx, |friends, cx| friends.presences_changed(&presences, cx)),
            GatewayEvent::MembersChunk(chunk) => {
                let guild_id = chunk
                    .guild_id
                    .or_else(|| self.guild.as_ref().map(|guild| guild.id));
                if let Some(guild_id) = guild_id {
                    let members = chunk.into_members();
                    self.friends
                        .update(cx, |friends, cx| friends.member_presences(&members, cx));
                    self.directory
                        .update(cx, |dir, cx| dir.ingest_members(&guild_id, &members, cx));
                }
            }
            GatewayEvent::MemberList(update) => {
                self.friends.update(cx, |friends, cx| {
                    friends.member_presences(update.members(), cx)
                });
                self.directory
                    .update(cx, |dir, cx| dir.ingest_member_list(&update, cx));
                if let Some(members) = &self.members {
                    members
                        .view
                        .update(cx, |members, cx| members.apply_live(update, cx));
                }
            }
            GatewayEvent::GuildVoiceStates(guild) => {
                self.servers
                    .update(cx, |rail, cx| rail.announce(guild.id, cx));
                if let Some(emotes) = &self.emotes
                    && emotes.read(cx).id == guild.id
                    && let Some(emojis) = guild.emojis
                {
                    emotes.update(cx, |emotes, cx| emotes.replace_live(emojis, cx));
                }
                let owner_id = guild.properties.as_ref().and_then(|props| props.owner_id);
                self.directory.update(cx, |dir, cx| {
                    dir.ingest_guild_snapshot(
                        &guild.id,
                        owner_id,
                        guild.members,
                        guild.presences,
                        &guild.voice_states,
                        cx,
                    );
                });
                if !guild.roles.is_empty() {
                    if self.guild.as_ref().is_some_and(|open| open.id == guild.id)
                        && let Some(roles) = &self.roles
                    {
                        roles.update(cx, |roles, cx| roles.seed(guild.roles, cx));
                    } else if let Some(kept) = self.guilds.get(&guild.id) {
                        kept.roles
                            .update(cx, |roles, cx| roles.seed(guild.roles, cx));
                    } else {
                        self.ready_roles.insert(guild.id, guild.roles);
                    }
                }
                self.voice.update(cx, |voice, cx| {
                    voice.replace_guild(&guild.id, guild.voice_states, self.session.media(), cx)
                });
                if self.guild.as_ref().is_some_and(|open| open.id == guild.id) {
                    cx.notify();
                }
                self.guild_features_changed(
                    guild.id,
                    guild.properties.and_then(|p| p.features),
                    cx,
                );
            }
            GatewayEvent::VoiceState(state) => {
                self.directory
                    .update(cx, |dir, cx| dir.ingest_voice_state(&state, cx));
                self.voice
                    .update(cx, |voice, cx| voice.apply(state, self.session.media(), cx));
            }
            GatewayEvent::VoiceMoved(Some(channel)) => self.call_moved(channel, cx),
            GatewayEvent::VoiceMoved(None) => {
                if self.call.is_some() {
                    self.leave(cx);
                }
            }
            GatewayEvent::VoiceServer(server) => {
                if let Some(call) = &self.call {
                    call.call.update(cx, |call, cx| call.connect(server, cx));
                }
            }
            GatewayEvent::VoiceRefused { code, message } => {
                if let Some(call) = &self.call {
                    call.call
                        .update(cx, |call, cx| call.refused(&code, &message, cx));
                }
            }
        }
    }

    fn guild_members(
        &self,
        guild: &GuildId,
        roles: Entity<GuildRoles>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> GuildMembers {
        let session = self.session.clone();
        let view = cx.new(|cx| MemberListView::new(session, *guild, roles, cx));
        let ranges = cx.subscribe(&view, |this, _, event: &MemberRangesChanged, cx| {
            if this.members_open
                && let Some(chat) = this.shown_chat()
                && chat.read(cx).channel_id() == &event.0
            {
                this.gateway
                    .subscribe_members(Some((event.0, event.1.clone())));
            }
        });
        let profile = cx.subscribe_in(&view, window, Self::open_profile);
        GuildMembers {
            view,
            _subscriptions: [ranges, profile],
        }
    }

    fn show_members(&self, cx: &mut Context<Self>) {
        if let (Some(chat), Some(members)) = (self.shown_chat(), &self.members) {
            let id = *chat.read(cx).channel_id();
            members
                .view
                .update(cx, |members, cx| members.show_channel(id, cx));
        }
    }

    fn hide_members(&self, cx: &mut Context<Self>) {
        self.gateway.subscribe_members(None);
        if let Some(members) = &self.members {
            members.view.update(cx, |members, _| members.hide());
        }
    }

    fn toggle_members(&mut self, cx: &mut Context<Self>) {
        self.members_open = !self.members_open;
        let members_open = self.members_open;
        AppSettings::update(cx, |s| s.members_open = members_open);
        if self.members_open {
            self.show_members(cx);
        } else {
            // Stop live member updates while closed, keeping the last rendered
            // rows intact during the slide-out animation.
            self.gateway.subscribe_members(None);
            if let Some(members) = &self.members {
                members.view.update(cx, |members, _| members.pause());
            }
        }
        let open = self.members_open && self.shown_chat().is_some();
        self.member_drawer
            .update(cx, |drawer, cx| drawer.set_open(open, false, cx));
        cx.notify();
    }

    fn chat_header(&self, name: SharedString, cx: &mut Context<Self>) -> PaneHeader {
        if self.guild.is_none() {
            return PaneHeader::new(IconName::MessageCircle, name);
        }
        let tooltip = if self.members_open {
            "Hide member list"
        } else {
            "Show member list"
        };
        let members = tool_button("toggle-members", IconName::Users, self.members_open, cx)
            .tip(tooltip)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_members(cx)));
        PaneHeader::new(IconName::Hash, name).tool(members)
    }

    fn open_image_preview(
        &mut self,
        _: &Entity<ChannelView>,
        image: &ImagePreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let images = self.images.clone();
        self.show_overlay(window, cx, |focus, _, cx| {
            ImagePreviewOverlay::new(image.clone(), images, focus, cx)
        });
    }

    fn confirm_delete(
        &mut self,
        chat: &Entity<ChannelView>,
        request: &DeleteRequested,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = chat.downgrade();
        self.show_overlay(window, cx, |focus, _, _| {
            DeleteConfirm::new(chat, request, focus)
        });
    }

    fn open_reaction_picker(
        &mut self,
        chat: &Entity<ChannelView>,
        request: &ReactionPickRequested,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((beside, at)) = self.suppressed_picker.take()
            && beside == request.beside
            && at.elapsed() < Duration::from_millis(600)
        {
            return;
        }
        let server = chat
            .read(cx)
            .emotes()
            .zip(self.guild.as_ref())
            .map(|(emotes, guild)| Server {
                emotes,
                name: guild.name.clone(),
                icon: guild.icon.clone(),
            });
        let media = self.session.media().clone();
        let (chat, message) = (chat.downgrade(), request.message);
        let on_pick = Box::new(
            move |emoji: ReactionEmoji, window: &mut Window, cx: &mut App| {
                chat.update(cx, |chat, cx| match &message {
                    Some(message) => chat.react(message, emoji, true, window, cx),
                    None => chat.insert_emoji(emoji, window, cx),
                })
                .ok();
            },
        );
        if let Some(picker) = self.show_overlay(window, cx, |focus, window, cx| {
            EmojiPicker::new(request.beside, on_pick, focus, server, media, window, cx)
        }) {
            self.active_picker = Some((picker, request.beside));
        }
    }

    fn open_profile<T>(
        &mut self,
        _: &Entity<T>,
        request: &ProfileRequested,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Gesture::Pointed { entered } = request.gesture {
            return self.point(Aim::Profile(request.user.id), entered, cx);
        }
        if let Some((user_id, beside, at)) = self.suppressed_profile.take()
            && user_id == request.user.id
            && beside == request.beside
            && at.elapsed() < Duration::from_millis(600)
        {
            return;
        }
        let guild = self
            .guild
            .as_ref()
            .map(|guild| guild.id)
            .zip(self.roles.clone());
        let profile = self
            .lookahead
            .profile(guild.as_ref().map(|(id, _)| id), &request.user.id);
        let media = self.session.media().clone();
        let presence = self
            .members
            .as_ref()
            .and_then(|members| members.view.read(cx).presence(&request.user.id))
            .or_else(|| self.friends.read(cx).presence(&request.user.id))
            .or_else(|| (request.user.id == self.me.id).then_some(Presence::Online));
        if let Some(card) = self.show_overlay(window, cx, |focus, _, cx| {
            let request = request.clone();
            ProfileCard::new(request, profile, media, guild, focus, cx).presence(presence)
        }) {
            self.active_profile = Some((card, request.user.id, request.beside));
        }
    }

    fn emote_permissions(&self, cx: &App) -> (bool, bool) {
        let Some(guild) = &self.guild else {
            return (false, false);
        };
        let directory = self.directory.read(cx);
        let owner = guild
            .owner_id
            .as_ref()
            .or_else(|| directory.owner_id(&guild.id));
        let permissions = self.roles.as_ref().map_or_else(
            || guild.permissions.unwrap_or_default(),
            |roles| {
                roles.read(cx).roles().guild_permissions(
                    &guild.id,
                    directory.member_roles(&guild.id, &self.me.id),
                    guild.permissions,
                )
            },
        );
        let admin = owner == Some(&self.me.id) || permissions.contains(Permissions::ADMINISTRATOR);
        (
            admin || permissions.contains(Permissions::CREATE_EXPRESSIONS),
            admin || permissions.contains(Permissions::MANAGE_EXPRESSIONS),
        )
    }

    fn sync_emote_menu(&self, cx: &mut Context<Self>) {
        let (create, manage) = self.emote_permissions(cx);
        self.channels.update(cx, |channels, cx| {
            channels.set_emoji_settings(create || manage, cx)
        });
    }

    fn open_community_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (create, manage) = self.emote_permissions(cx);
        let Some((guild, emotes)) = self.guild.as_ref().zip(self.emotes.clone()) else {
            return;
        };
        if !create && !manage {
            return;
        }
        let community = Community {
            name: guild.name.clone(),
            icon: guild.icon.clone(),
        };
        let limits = self.limits.emoji(&guild.id);
        let (session, me) = (self.session.clone(), self.me.id);
        let access = Access { create, manage };
        let emoji = cx.new(|cx| EmojiPage::new(emotes, session, me, access, limits, window, cx));
        if self
            .show_overlay(window, cx, |focus, _, _| {
                CommunitySettings::new(focus, community, emoji)
            })
            .is_some()
        {
            self.page_cover = Some(PageCover::cover(Instant::now()));
        }
    }

    fn open_settings(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let user = self.me.clone();
        let sign_out = self.sign_out.clone();
        let profile = self.guild.as_ref().map(|guild| ProfileSource {
            pending: self.lookahead.profile(Some(&guild.id), &user.id),
            media: self.session.media().clone(),
            guild: guild.id,
            presence: self
                .members
                .as_ref()
                .and_then(|members| members.view.read(cx).presence(&user.id)),
        });
        if self
            .show_overlay(window, cx, |focus, window, cx| {
                SettingsOverlay::new(focus, user, sign_out, profile, page, window, cx)
            })
            .is_some()
        {
            self.page_cover = Some(PageCover::cover(Instant::now()));
        }
    }

    /// Follows the clip watched fullscreen: shows it over everything, in a
    /// fullscreen window, and undoes both once it leaves.
    fn theater_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stage = Theater::stage(cx).cloned();
        let showing = self
            .screening
            .as_ref()
            .map(|screening| &screening.stage.player);
        if stage.as_ref().map(|stage| &stage.player) == showing {
            return;
        }
        if let Some(screening) = self.screening.take() {
            self.close_overlay(window, cx);
            if screening.made_fullscreen && window.is_fullscreen() {
                window.toggle_fullscreen();
            }
            let shown = screening.stage.shown;
            screening
                .stage
                .player
                .update(cx, |player, _| player.resize(shown, window.scale_factor()));
        }
        let Some(stage) = stage else {
            return;
        };
        // Another overlay covers the clip; it cannot go fullscreen over it.
        if self.overlay.is_some() {
            Theater::leave(cx);
            return;
        }
        let made_fullscreen = !window.is_fullscreen();
        if made_fullscreen {
            window.toggle_fullscreen();
        }
        let shown = stage.clone();
        self.show_overlay(window, cx, |focus, window, cx| {
            VideoOverlay::new(shown, focus, window, cx)
        });
        self.screening = Some(Screening {
            stage,
            made_fullscreen,
        });
    }

    fn show_overlay<T: Render + EventEmitter<OverlayCloseRequested>>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        build: impl FnOnce(FocusHandle, &mut Window, &mut Context<T>) -> T,
    ) -> Option<Entity<T>> {
        if self.overlay.is_some() {
            return None;
        }
        let previous_focus = window.focused(cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let view = cx.new(|cx| build(focus.clone(), window, cx));
        let closed = cx.subscribe_in(
            &view,
            window,
            |this, _, _: &OverlayCloseRequested, window, cx| this.close_overlay(window, cx),
        );
        self.overlay = Some(OpenOverlay {
            view: view.clone().into(),
            focus,
            previous_focus,
            _closed: closed,
        });
        cx.notify();
        Some(view)
    }

    /// Drops the overlay and gives focus back to what held it before, unless
    /// something outside the overlay took it, as a click beside a card does.
    fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(overlay) = self.overlay.take() else {
            return;
        };
        if let Some(cover) = &mut self.page_cover {
            cover.uncover(Instant::now(), cx.reduce_motion());
        }
        if let Some((card, user_id, beside)) = self.active_profile.take()
            && card.read(cx).dismissed_on_trigger()
        {
            self.suppressed_profile = Some((user_id, beside, Instant::now()));
        }
        if let Some((picker, beside)) = self.active_picker.take()
            && picker.read(cx).dismissed_on_trigger()
        {
            self.suppressed_picker = Some((beside, Instant::now()));
        }
        let taken = window
            .focused(cx)
            .is_some_and(|focused| !overlay.focus.contains(&focused, window));
        match &overlay.previous_focus {
            _ if taken => {}
            Some(previous) => previous.focus(window, cx),
            None => window.blur(cx),
        }
        cx.notify();
    }
    /// How much of the app shows under a page cover, drawing the fade's next
    /// frame while it moves and dropping the cover once the app is back.
    fn app_shown(&mut self, window: &mut Window, cx: &mut App) -> f32 {
        let (now, reduce_motion) = (Instant::now(), cx.reduce_motion());
        if self
            .page_cover
            .as_ref()
            .is_some_and(|cover| cover.lifted(now, reduce_motion))
        {
            self.page_cover = None;
        }
        let shown = match &self.page_cover {
            Some(cover) => {
                if cover.moving(now, reduce_motion) {
                    window.request_animation_frame();
                }
                cover.app_shown(now, reduce_motion)
            }
            None => 1.,
        };
        let covered = shown <= 0.;
        if cx.try_global::<PageCovered>().map(|c| c.0) != Some(covered) {
            cx.set_global(PageCovered(covered));
        }
        shown
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let app_shown = self.app_shown(window, cx);
        // Each page fades in when it opens: keyed by the page, so a new one
        // starts its own fade.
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
                    // The members open under the header, so it keeps its width.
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
        // Two floating panels on the window frost: the sidebar, which holds
        // the channels and the dock, and the content sheet. The rail sits
        // bare on the frost beside them.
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
                    // Inset like the composer, so the two bars share a line.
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
        // `div().image_cache(...)` keeps the image cache active across
        // `request_layout`, `prepaint`, and `paint` (unlike `image_cache(...)`,
        // which omits `prepaint`), so views rebuilt during prepaint — such as
        // retained views or virtualised list rows — never miss the cache and
        // flicker on first hover.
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
                    // Floating Picture-in-Picture stream, draggable across the entire window.
                    .children(self.call.as_ref().map(|call| call.pip.clone())),
            )
            // Each overlay already defers itself via `overlay::render`.
            .children(self.overlay.as_ref().map(|overlay| overlay.view.clone()))
            .children(
                self.flood
                    .as_ref()
                    .map(|(flood, _)| deferred(flood.clone()).with_priority(2)),
            )
    }
}

/// The sheet before a channel opens: blank glass that still drags the window.
fn empty_pane() -> AnyElement {
    drag_region(div().id("empty-pane"))
        .size_full()
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use fluxer_model::RoleId;

    use super::{
        App, ChannelSelected, ChannelView, Context, Entity, GatewayEvent, GuildRail, MainView,
    };

    impl MainView {
        pub(crate) fn select_channel_for_test(
            &self,
            channel: ChannelSelected,
            cx: &mut Context<Self>,
        ) {
            self.channels.update(cx, |_, cx| cx.emit(channel));
        }

        pub(crate) fn apply_live_for_test(&mut self, event: GatewayEvent, cx: &mut Context<Self>) {
            self.apply_live(event, cx);
        }

        pub(crate) fn active_chat_for_test(&self) -> Option<&Entity<ChannelView>> {
            self.shown_chat()
        }

        pub(crate) fn servers_for_test(&self) -> &Entity<GuildRail> {
            &self.servers
        }

        pub(crate) fn open_guild_for_test(&self) -> Option<&str> {
            self.guild.as_ref().map(|guild| guild.name.as_ref())
        }

        pub(crate) fn open_role_for_test(&self, role: RoleId, cx: &App) -> Option<String> {
            let roles = self.roles.as_ref()?.read(cx).roles();
            roles.get(role).map(|role| role.name.clone())
        }

        pub(crate) fn evict_cached_chats_for_test(&mut self) {
            self.chats = super::Remembered::new(super::KEPT_CHATS);
        }
    }
}
