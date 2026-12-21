use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::style::{card, row};
use crate::chat::Author;
use crate::friends::Friends;
use crate::settings::AppSettings;
use crate::shell::main_view::MainView;
use fluxer_model::{RelationshipKind, UserId};
use lemon_components::button::IconButton;
use lemon_components::slider::PercentSlider;
use lemon_theme::tokens::{ControlSize, TextSize, Tokens};
use lemon_voice::UserAudio;

pub(crate) struct CurrentUser(pub UserId);

impl Global for CurrentUser {}

impl CurrentUser {
    pub(crate) fn is_me(id: &UserId, cx: &App) -> bool {
        cx.try_global::<Self>().is_some_and(|me| me.0 == *id)
    }
}

pub(crate) struct UserMenu;

impl UserMenu {
    pub fn attach(element: Stateful<Div>, user: &Author) -> ContextMenu<Stateful<Div>> {
        let user = user.id;
        element.context_menu(move |menu, _, cx| Self::profile_items(card(menu), &user, cx))
    }

    pub fn attach_voice(
        element: Stateful<Div>,
        user: &Author,
        show_watch_stream: bool,
    ) -> ContextMenu<Stateful<Div>> {
        let user_id = user.id;
        element.context_menu(move |menu, _, cx| {
            let menu = card(menu).when(show_watch_stream, |menu| {
                menu.item(row("Watch stream", IconName::MonitorPlay).disabled())
                    .separator()
            });
            let menu = if !CurrentUser::is_me(&user_id, cx)
                && let Some(settings) = AppSettings::try_get(cx)
            {
                let current = settings.audio.user_audio(user_id);
                let slider_user = user_id;
                let mute_user = user_id;
                let mute_item = if current.muted {
                    row("Unmute locally", IconName::Volume2)
                } else {
                    row("Mute locally", IconName::VolumeX)
                }
                .on_click(move |_, _, cx| {
                    AppSettings::update(cx, |s| s.audio.toggle_user_mute(mute_user));
                });
                menu.item(PopupMenuItem::element(move |_, cx| {
                    user_volume_control(&slider_user, cx)
                }))
                .item(mute_item)
                .separator()
            } else {
                menu
            };
            Self::profile_items(menu, &user_id, cx)
        })
    }

    fn profile_items(menu: PopupMenu, user: &UserId, cx: &App) -> PopupMenu {
        menu.item(row("View profile", IconName::CircleUser).disabled())
            .when_some(MainView::message_action(user, cx), |menu, message| {
                menu.item(row("Message", IconName::MessageCircle).on_click(message))
            })
            .when_some(friend_item(user, cx), |menu, item| menu.item(item))
    }
}

fn friend_item(user: &UserId, cx: &App) -> Option<PopupMenuItem> {
    if CurrentUser::is_me(user, cx) {
        return None;
    }
    let Some(friends) = Friends::shared(cx) else {
        return Some(row("Add friend", IconName::UserPlus).disabled());
    };
    let friends = friends.read(cx);
    let (label, icon) = match friends.kind(user) {
        Some(RelationshipKind::Friend) => {
            return Some(row("Friends", IconName::UserCheck).disabled());
        }
        Some(RelationshipKind::Outgoing) => {
            return Some(row("Request sent", IconName::Clock).disabled());
        }
        Some(RelationshipKind::Other) => return None,
        Some(RelationshipKind::Incoming) => ("Accept friend request", IconName::UserCheck),
        None => ("Add friend", IconName::UserPlus),
    };
    let item = row(label, icon);
    if friends.busy() {
        return Some(item.disabled());
    }
    let user = *user;
    Some(item.on_click(move |_, window, cx| {
        if let Some(friends) = Friends::shared(cx) {
            friends.update(cx, |friends, cx| friends.befriend(&user, window, cx));
        }
    }))
}

fn user_volume_control(user: &UserId, cx: &App) -> Stateful<Div> {
    let user = *user;
    let volume = AppSettings::get(cx).audio.user_audio(user).volume;
    let default = UserAudio::default().volume;
    let set = move |volume, cx: &mut App| {
        AppSettings::update(cx, |s| s.audio.set_user_volume(user, volume));
    };
    let reset = (volume != default).then(|| {
        IconButton::new("user-volume-reset", IconName::RotateCcw, "Reset to 100%")
            .small()
            .on_click(move |_, window, cx| {
                set(default, cx);
                window.refresh();
            })
    });
    v_flex()
        .id("user-volume-row")
        .w(px(196.))
        .px(px(4.))
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            h_flex()
                .h(ControlSize::Small.height())
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(TextSize::Caption)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(Tokens::get(cx).ink)
                        .child("User volume"),
                )
                .children(reset),
        )
        .child(
            PercentSlider::new(format!("user-volume-{user}"), "User volume", volume, set)
                .max(UserAudio::MAX_VOLUME),
        )
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::{AppSettings, Author, CurrentUser, UserId, UserMenu};
    use gpui_kit::base::{Root, test_support as observation};
    use gpui_kit::{
        AppContext as _, Context, InteractiveElement as _, IntoElement, Modifiers, MouseButton,
        Render, Styled as _, TestAppContext, Window, div, point, px,
    };

    struct ParticipantRow(Author);

    impl Render for ParticipantRow {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            UserMenu::attach_voice(
                div()
                    .id("participant")
                    .w(px(100.))
                    .h(px(30.))
                    .debug_selector(|| "participant".to_owned()),
                &self.0,
                false,
            )
        }
    }

    #[gpui_kit::test]
    fn dragging_and_resetting_participant_volume_keeps_the_menu_open(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            AppSettings::default().install(cx);
            cx.set_global(CurrentUser(UserId::new(1)));
        });
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| {
                ParticipantRow(Author {
                    id: UserId::new(2),
                    name: "Other participant".into(),
                    avatar: None,
                })
            });
            Root::new(view, window, cx)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let trigger = cx.debug_bounds("participant").unwrap().center();
        cx.simulate_mouse_down(trigger, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(trigger, MouseButton::Right, Modifiers::default());
        cx.run_until_parked();

        let thumb = cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            observation::find(window, &[], &("slider-thumb", 0u32).into())
                .unwrap()
                .bounds()
                .center()
        });
        let target = point(thumb.x + px(42.), thumb.y);
        cx.simulate_mouse_move(thumb, None, Modifiers::default());
        cx.simulate_mouse_down(thumb, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(
            point(thumb.x + px(8.), thumb.y),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_mouse_move(target, Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(target, MouseButton::Left, Modifiers::default());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(AppSettings::get(cx).audio.user_audio(UserId::new(2)).volume > 100);
            assert_eq!(
                AppSettings::get(cx).audio.user_audio(UserId::new(1)).volume,
                100
            );
        });

        let reset = cx.debug_bounds("user-volume-reset").unwrap().center();
        cx.simulate_mouse_move(reset, None, Modifiers::default());
        cx.simulate_click(reset, Modifiers::default());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert_eq!(
                AppSettings::get(cx).audio.user_audio(UserId::new(2)).volume,
                100
            );
            assert!(observation::find(window, &[], &("slider-thumb", 0u32).into()).is_some());
        });
    }
}
