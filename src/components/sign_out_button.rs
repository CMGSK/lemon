use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    v_flex,
};
use gpui_kit::*;

pub(crate) struct SignOutRequested;

pub(crate) struct SignOutButton {
    focus: FocusHandle,
    pending: bool,
    error: Option<String>,
}

impl EventEmitter<SignOutRequested> for SignOutButton {}

impl Focusable for SignOutButton {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SignOutButton {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            pending: false,
            error: None,
        }
    }

    pub(crate) fn show_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.pending = false;
        self.error = Some(error);
        cx.notify();
    }
}

impl Render for SignOutButton {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let danger = cx.theme().danger;
        v_flex()
            .items_start()
            .gap_1()
            .child(
                Button::new("settings-sign-out")
                    .custom(ButtonCustomVariant::new(cx).foreground(danger))
                    .small()
                    .icon(IconName::LogOut)
                    .label(if self.pending {
                        "Signing out…"
                    } else {
                        "Sign Out"
                    })
                    .track_focus(&self.focus)
                    .disabled(self.pending)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.pending {
                            this.pending = true;
                            this.error = None;
                            cx.emit(SignOutRequested);
                            cx.notify();
                        }
                    })),
            )
            .children(
                self.error
                    .as_ref()
                    .map(|error| div().text_sm().text_color(danger).child(error.clone())),
            )
    }
}
