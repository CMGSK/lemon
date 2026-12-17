//! The card under the sidebar: the call you're in, if any, over who you are.
//!
//! Its own view, so call changes re-render the card, not the window.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::chat::Author;
use crate::components::user_dock::UserDock;
use crate::components::voice_members::VoiceMembers;
use crate::components::voice_panel::{ShowCall, VoicePanel};
use crate::design::surface::raised;
use crate::design::tokens::Tokens;
use crate::voice::VoiceCall;

pub struct Dock {
    me: Author,
    voice: Entity<VoiceMembers>,
    call: Option<DockedCall>,
}

struct DockedCall {
    call: Entity<VoiceCall>,
    panel: Entity<VoicePanel>,
    _subscriptions: [Subscription; 2],
}

/// Asks to open settings.
pub struct SettingsRequested;

impl EventEmitter<SettingsRequested> for Dock {}
impl EventEmitter<ShowCall> for Dock {}

impl Dock {
    pub fn new(me: Author, voice: Entity<VoiceMembers>) -> Self {
        Self {
            me,
            voice,
            call: None,
        }
    }

    /// Docks the call you joined, with the server it is in.
    pub fn set_call(
        &mut self,
        call: Option<(Entity<VoiceCall>, SharedString)>,
        cx: &mut Context<Self>,
    ) {
        self.call = call.map(|(call, guild)| {
            let voice = self.voice.clone();
            let panel = cx.new(|cx| VoicePanel::new(call.clone(), voice, guild, cx));
            DockedCall {
                _subscriptions: [
                    // Mute and deafen in the user row follow the call.
                    cx.observe(&call, |_, _, cx| cx.notify()),
                    cx.subscribe(&panel, |_, _, _: &ShowCall, cx| cx.emit(ShowCall)),
                ],
                call,
                panel,
            }
        });
        cx.notify();
    }
}

impl Render for Dock {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        raised(cx)
            .flex()
            .flex_col()
            .when_some(self.call.as_ref(), |dock, docked| {
                dock.child(docked.panel.clone())
                    .child(div().h(px(1.)).mx(px(10.)).bg(t.hairline))
            })
            .child(UserDock::new(
                self.me.clone(),
                self.call.as_ref().map(|docked| docked.call.clone()),
                cx.listener(|_, _, _, cx| cx.emit(SettingsRequested)),
            ))
    }
}
