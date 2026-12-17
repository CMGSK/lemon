//! The card under the sidebar: the call you're in, if any, over who you are.
//!
//! Its own view, so call changes re-render the card, not the window.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::call_bar::ShowCall;
use crate::components::chat::Author;
use crate::components::user_dock::UserDock;
use crate::components::voice_panel::VoicePanel;
use crate::design::surface::raised;
use crate::design::tokens::Tokens;
use crate::voice::VoiceCall;

pub struct Dock {
    me: Author,
    call: Option<DockedCall>,
}

struct DockedCall {
    call: Entity<VoiceCall>,
    /// The server the call is in, which can differ from the one open.
    guild: SharedString,
    _observed: Subscription,
}

/// Asks to open settings.
pub struct SettingsRequested;

impl EventEmitter<SettingsRequested> for Dock {}
impl EventEmitter<ShowCall> for Dock {}

impl Dock {
    pub fn new(me: Author) -> Self {
        Self { me, call: None }
    }

    pub fn set_call(
        &mut self,
        call: Option<(Entity<VoiceCall>, SharedString)>,
        cx: &mut Context<Self>,
    ) {
        self.call = call.map(|(call, guild)| DockedCall {
            _observed: cx.observe(&call, |_, _, cx| cx.notify()),
            call,
            guild,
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
                dock.child(VoicePanel::new(
                    docked.call.clone(),
                    docked.guild.clone(),
                    cx.listener(|_, _, _, cx| cx.emit(ShowCall)),
                ))
                .child(div().h(px(1.)).mx(px(10.)).bg(t.hairline))
            })
            .child(UserDock::new(
                self.me.clone(),
                self.call.as_ref().map(|docked| docked.call.clone()),
                cx.listener(|_, _, _, cx| cx.emit(SettingsRequested)),
            ))
    }
}
