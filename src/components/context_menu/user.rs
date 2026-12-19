use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{ContextMenu, ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::style::{card, row};
use crate::api::{RelationshipKind, UserId};
use crate::components::chat::Author;
use crate::components::friends::Friends;
use crate::components::main_view::MainView;
use crate::design::surface::Tip as _;
use crate::design::tokens::Tokens;
use crate::settings::AppSettings;
use crate::voice::UserAudio;

/// The signed-in user's ID, so user menus know not to show per-user volume
/// controls on yourself.
pub(crate) struct CurrentUser(pub UserId);

impl Global for CurrentUser {}

impl CurrentUser {
    pub(crate) fn is_me(id: &UserId, cx: &App) -> bool {
        cx.try_global::<Self>().is_some_and(|me| me.0 == *id)
    }
}

pub(in crate::components) struct UserMenu;

impl UserMenu {
    pub fn attach(element: Stateful<Div>, user: &Author) -> ContextMenu<Stateful<Div>> {
        let user = user.id.clone();
        element.context_menu(move |menu, _, cx| Self::profile_items(card(menu), &user, cx))
    }

    pub fn attach_voice(
        element: Stateful<Div>,
        user: &Author,
        show_watch_stream: bool,
    ) -> ContextMenu<Stateful<Div>> {
        let user_id = user.id.clone();
        element.context_menu(move |menu, _, cx| {
            let menu = card(menu).when(show_watch_stream, |menu| {
                menu.item(row("Watch stream", IconName::MonitorPlay).disabled())
                    .separator()
            });
            let menu = if !CurrentUser::is_me(&user_id, cx)
                && let Some(settings) = AppSettings::try_get(cx)
            {
                let current = settings.audio.user_audio(user_id.as_str());
                let slider_user = user_id.clone();
                let mute_user = user_id.clone();
                let mute_item = if current.muted {
                    row("Unmute locally", IconName::Volume2)
                } else {
                    row("Mute locally", IconName::VolumeX)
                }
                .on_click(move |_, _, cx| {
                    AppSettings::update(cx, |s| s.audio.toggle_user_mute(mute_user.as_str()));
                });
                menu.item(PopupMenuItem::element(move |window, cx| {
                    user_volume_control(&slider_user, window, cx)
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

/// Where you stand with `user`, and the step that moves you closer. Nothing
/// on yourself, or on someone you blocked.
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
    let user = user.clone();
    Some(item.on_click(move |_, window, cx| {
        if let Some(friends) = Friends::shared(cx) {
            friends.update(cx, |friends, cx| friends.befriend(&user, window, cx));
        }
    }))
}

/// Interactive per-user volume slider inside a context menu. Stops click
/// propagation so dragging or resetting the volume doesn't dismiss the menu.
fn user_volume_control(user: &UserId, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let key = SharedString::from(format!("user-volume-slider-{}", user.as_str()));
    let slider_user = user.clone();
    let current = AppSettings::get(cx).audio.user_audio(user.as_str());
    let state = window.use_keyed_state(key, cx, |_, cx| {
        let slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(f32::from(UserAudio::MAX_VOLUME))
                .step(1.)
                .default_value(f32::from(current.volume))
        });
        let changes = cx.subscribe(&slider, move |_, _, event: &SliderEvent, cx| {
            let (SliderEvent::Change(range) | SliderEvent::Release(range)) = event;
            let next = range
                .end()
                .round()
                .clamp(0., f32::from(UserAudio::MAX_VOLUME)) as u8;
            if AppSettings::get(cx)
                .audio
                .user_audio(slider_user.as_str())
                .volume
                != next
            {
                AppSettings::update(cx, |s| s.audio.set_user_volume(slider_user.as_str(), next));
                cx.notify();
            }
        });
        (slider, changes)
    });

    let slider = state.read(cx).0.clone();
    slider.update(cx, |slider, cx| {
        if slider.value().end().round() != f32::from(current.volume) {
            slider.set_value(f32::from(current.volume), window, cx);
        }
    });

    let t = Tokens::get(cx);
    let (ink, muted_ink) = (t.ink, t.ink_muted);
    let reset_user = user.clone();
    let default = UserAudio::default().volume;
    let readout = div()
        .id("user-volume-reset")
        .debug_selector(|| "user-volume-reset".to_owned())
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(muted_ink)
        .child(format!("{}%", current.volume))
        .when(current.volume != default, |el| {
            el.cursor_pointer()
                .hover(move |s| s.text_color(ink))
                .tip("Reset to 100%")
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    AppSettings::update(cx, |s| {
                        s.audio.set_user_volume(reset_user.as_str(), default)
                    });
                    state.update(cx, |_, cx| cx.notify());
                })
        });

    v_flex()
        .id("user-volume-row")
        .w(px(196.))
        .px(px(4.))
        .py(px(4.))
        .gap(px(6.))
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ink)
                        .child("User volume"),
                )
                .child(readout),
        )
        .child(Slider::new(&slider).accessibility_label("User volume"))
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
            cx.set_global(CurrentUser(UserId::new("1")));
        });
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|_| {
                ParticipantRow(Author {
                    id: UserId::new("2"),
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
            assert!(AppSettings::get(cx).audio.user_audio("2").volume > 100);
            assert_eq!(AppSettings::get(cx).audio.user_audio("1").volume, 100);
        });

        let reset = cx.debug_bounds("user-volume-reset").unwrap().center();
        cx.simulate_mouse_move(reset, None, Modifiers::default());
        cx.simulate_click(reset, Modifiers::default());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert_eq!(AppSettings::get(cx).audio.user_audio("2").volume, 100);
            assert!(observation::find(window, &[], &("slider-thumb", 0u32).into()).is_some());
        });
    }
}
