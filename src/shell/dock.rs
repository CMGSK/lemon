use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::call::mute_button::MuteButton;
use crate::call::panel::{ShowCall, VoicePanel};
use crate::call::{VoiceCall, VoiceSwitches};
use crate::chat::Author;
use crate::members::profile_trigger::{ProfileRequested, emit_from};
use crate::shell::user_dock::{self, UserDock};
use lemon_theme::motion;
use lemon_theme::tokens::{GUTTER, Radius, Tokens};

pub struct Dock {
    me: Author,
    call: Option<DockedCall>,
    mute: Entity<MuteButton>,
    _switches: Subscription,
}

const CALL_CARD_ROOM: f32 = 110.;

struct DockedCall {
    panel: Entity<VoicePanel>,
    joined: bool,
    _show: Subscription,
}

pub struct SettingsRequested;

impl EventEmitter<SettingsRequested> for Dock {}
impl EventEmitter<ShowCall> for Dock {}
impl EventEmitter<ProfileRequested> for Dock {}

impl Dock {
    pub fn new(me: Author, cx: &mut Context<Self>) -> Self {
        Self {
            me,
            call: None,
            mute: cx.new(|cx| MuteButton::new(user_dock::mute_look, None, cx)),
            _switches: cx.observe_global::<VoiceSwitches>(|_, cx| cx.notify()),
        }
    }

    pub fn set_call(
        &mut self,
        call: Option<(Entity<VoiceCall>, SharedString)>,
        cx: &mut Context<Self>,
    ) {
        match call {
            Some((call, guild)) => {
                let panel = cx.new(|cx| VoicePanel::new(call.clone(), guild, cx));
                let talking = call.read(cx).muted_voice().clone();
                self.mute
                    .update(cx, |mute, cx| mute.follow(Some(talking), cx));
                self.call = Some(DockedCall {
                    _show: cx.subscribe(&panel, |_, _, _: &ShowCall, cx| cx.emit(ShowCall)),
                    panel,
                    joined: true,
                });
            }
            None => {
                if let Some(docked) = &mut self.call {
                    docked.joined = false;
                }
                self.mute.update(cx, |mute, cx| mute.follow(None, cx));
            }
        }
        cx.notify();
    }
}

impl Render for Dock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.call.as_ref().and_then(|docked| {
            motion::presence("dock-call", docked.joined, motion::EXPRESSIVE, window, cx)
        });
        if shown.is_none() {
            self.call = None;
        }
        let in_voice = self.call.as_ref().is_some_and(|docked| docked.joined);
        let t = Tokens::get(cx);
        div()
            .bg(t.bar())
            .rounded(t.radius_within(Radius::Sheet, GUTTER))
            .overflow_hidden()
            .flex()
            .flex_col()
            .when_some(self.call.as_ref().zip(shown), |dock, (docked, shown)| {
                dock.child(
                    div()
                        .flex_none()
                        .max_h(px(CALL_CARD_ROOM * shown))
                        .overflow_hidden()
                        .opacity(shown)
                        .child(docked.panel.clone())
                        .child(div().h(px(1.)).mx(px(10.)).bg(t.hairline)),
                )
            })
            .child(UserDock::new(
                self.me.clone(),
                in_voice,
                self.mute.clone(),
                emit_from(cx.weak_entity()),
                cx.listener(|_, _, _, cx| cx.emit(SettingsRequested)),
            ))
    }
}
