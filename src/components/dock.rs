//! The card under the sidebar: the call you're in, if any, over who you are.
//!
//! Its own view, so call changes re-render the card, not the window.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::chat::Author;
use crate::components::profile_trigger::{ProfileRequested, emit_from};
use crate::components::user_dock::UserDock;
use crate::components::voice_panel::{ShowCall, VoicePanel};
use crate::design::motion;
use crate::design::tokens::{GUTTER, Radius, Tokens};
use crate::voice::{MutedVoiceLevel, VoiceCall, VoiceSwitches};

pub struct Dock {
    me: Author,
    call: Option<DockedCall>,
    _switches: Subscription,
}

/// Room the call card may take while it grows in or folds away: a little more
/// than it needs, so it never clips at rest.
const CALL_CARD_ROOM: f32 = 110.;

struct DockedCall {
    panel: Entity<VoicePanel>,
    /// For the mute button in the user row.
    talking: Entity<MutedVoiceLevel>,
    /// False once you hang up: the card stays until it has folded away.
    joined: bool,
    _show: Subscription,
    _talking: Subscription,
}

/// Asks to open settings.
pub struct SettingsRequested;

impl EventEmitter<SettingsRequested> for Dock {}
impl EventEmitter<ShowCall> for Dock {}
impl EventEmitter<ProfileRequested> for Dock {}

impl Dock {
    pub fn new(me: Author, cx: &mut Context<Self>) -> Self {
        Self {
            me,
            call: None,
            // The mic and headphone switches in the user row.
            _switches: cx.observe_global::<VoiceSwitches>(|_, cx| cx.notify()),
        }
    }

    /// Docks the call you joined, with the server it is in.
    pub fn set_call(
        &mut self,
        call: Option<(Entity<VoiceCall>, SharedString)>,
        cx: &mut Context<Self>,
    ) {
        match call {
            Some((call, guild)) => {
                let panel = cx.new(|cx| VoicePanel::new(call.clone(), guild, cx));
                let talking = call.read(cx).muted_voice().clone();
                self.call = Some(DockedCall {
                    _show: cx.subscribe(&panel, |_, _, _: &ShowCall, cx| cx.emit(ShowCall)),
                    _talking: cx.observe(&talking, |_, _, cx| cx.notify()),
                    talking,
                    panel,
                    joined: true,
                });
            }
            None => {
                if let Some(docked) = &mut self.call {
                    docked.joined = false;
                }
            }
        }
        cx.notify();
    }
}

impl Render for Dock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The call card grows in when you join and folds away when you leave.
        let shown = self.call.as_ref().and_then(|docked| {
            motion::presence("dock-call", docked.joined, motion::EXPRESSIVE, window, cx)
        });
        if shown.is_none() {
            self.call = None;
        }
        let in_voice = self.call.as_ref().is_some_and(|docked| docked.joined);
        let talking = match &self.call {
            Some(docked) if docked.joined => docked.talking.read(cx).get(),
            _ => 0.,
        };
        let t = Tokens::get(cx);
        // A filled bar inside the sidebar panel: no frame or lift of its own.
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
                talking,
                emit_from(cx.weak_entity()),
                cx.listener(|_, _, _, cx| cx.emit(SettingsRequested)),
            ))
    }
}
