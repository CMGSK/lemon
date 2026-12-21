use gpui_kit::assets::IconName;
use gpui_kit::component::v_flex;
use gpui_kit::*;

use lemon_components::control::Tone;
use lemon_components::feedback::Note;
use lemon_components::nav::NavItem;

pub(crate) struct SignOutRequested;

#[derive(Default)]
pub(crate) struct SignOutButton {
    pending: bool,
    error: Option<String>,
}

impl EventEmitter<SignOutRequested> for SignOutButton {}

impl SignOutButton {
    pub(crate) fn show_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.pending = false;
        self.error = Some(error);
        cx.notify();
    }
}

impl Render for SignOutButton {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = if self.pending {
            "Signing out…"
        } else {
            "Sign out"
        };
        let button = NavItem::new("settings-sign-out", IconName::LogOut, label)
            .tone(Tone::Danger)
            .disabled(self.pending)
            .on_click(cx.listener(|this, _, _, cx| {
                this.pending = true;
                this.error = None;
                cx.emit(SignOutRequested);
                cx.notify();
            }));
        v_flex().gap_1().child(button).children(
            self.error
                .clone()
                .map(|error| div().px(px(10.)).child(Note::error(error))),
        )
    }
}
