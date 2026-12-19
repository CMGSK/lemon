//! The card under the sidebar: the call you're in, if any, over who you are.
//!
//! Its own view, so call changes re-render the card, not the window.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::chat::Author;
use crate::components::user_dock::UserDock;
use crate::components::voice_members::VoiceMembers;
use crate::components::voice_panel::{ShowCall, VoicePanel};
use crate::design::tokens::{GUTTER, Radius, Tokens};
use crate::voice::VoiceCall;

pub struct Dock {
    me: Author,
    voice: Entity<VoiceMembers>,
    call: Option<DockedCall>,
}

struct DockedCall {
    call: Entity<VoiceCall>,
    panel: Entity<VoicePanel>,
    muted: bool,
    deafened: bool,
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
            let (muted, deafened) = {
                let state = call.read(cx);
                (state.muted(), state.deafened())
            };
            DockedCall {
                _subscriptions: [
                    // Mute and deafen in the user row follow the call; ignore
                    // unrelated call updates so `Dock` doesn't re-render.
                    cx.observe(&call, |this, call, cx| {
                        let Some(docked) = &mut this.call else {
                            return;
                        };
                        let state = call.read(cx);
                        let (muted, deafened) = (state.muted(), state.deafened());
                        if docked.muted != muted || docked.deafened != deafened {
                            docked.muted = muted;
                            docked.deafened = deafened;
                            cx.notify();
                        }
                    }),
                    cx.subscribe(&panel, |_, _, _: &ShowCall, cx| cx.emit(ShowCall)),
                ],
                call,
                panel,
                muted,
                deafened,
            }
        });
        cx.notify();
    }
}

impl Render for Dock {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        // A filled bar inside the sidebar panel: no frame or lift of its own.
        div()
            .bg(t.bar())
            .rounded(t.radius_within(Radius::Sheet, GUTTER))
            .overflow_hidden()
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
