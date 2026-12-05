use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _, ThemeMode,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::chat::Author;
use crate::components::modal_overlay::{self, OverlayCloseRequested};
use crate::components::sign_out_button::SignOutButton;
use crate::components::user_avatar::UserAvatar;
use crate::settings::AppSettings;

const SIDEBAR_SECTIONS: &[(&str, &[&str])] = &[
    ("Your Account", &["Account", "Privacy"]),
    (
        "App Settings",
        &[
            "Appearance",
            "Notifications",
            "Chat",
            "Voice and Video",
            "Accessibility",
            "Keybinds",
            "Advanced",
        ],
    ),
];

pub(super) struct SettingsOverlay {
    focus: FocusHandle,
    user: Author,
    sign_out: Entity<SignOutButton>,
}

impl EventEmitter<OverlayCloseRequested> for SettingsOverlay {}

impl SettingsOverlay {
    pub(super) fn new(focus: FocusHandle, user: Author, sign_out: Entity<SignOutButton>) -> Self {
        Self {
            focus,
            user,
            sign_out,
        }
    }

    fn sidebar(&self, search: &Entity<InputState>, cx: &App) -> Div {
        let theme = cx.theme();
        let search = Input::new(search).aria_label("Search settings").prefix(
            Icon::new(IconName::Search)
                .small()
                .text_color(theme.muted_foreground),
        );
        let profile = h_flex()
            .gap_2()
            .child(UserAvatar::new(
                self.user.name.clone(),
                self.user.avatar.clone(),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_semibold()
                    .child(self.user.name.clone()),
            )
            .child(
                Button::new("edit-settings-profile")
                    .outline()
                    .small()
                    .label("Edit")
                    .tab_stop(false),
            );

        v_flex()
            .w(px(272.))
            .max_w(relative(0.55))
            .flex_none()
            .min_h_0()
            .border_r_1()
            .border_color(theme.sidebar_border)
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(
                v_flex()
                    .flex_none()
                    .gap_3()
                    .p_3()
                    .child(search)
                    .child(profile),
            )
            .child(
                v_flex()
                    .id("settings-sidebar-sections")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_4()
                    .px_3()
                    .py_2()
                    .children(SIDEBAR_SECTIONS.iter().map(|&(title, items)| {
                        v_flex()
                            .flex_none()
                            .child(
                                div()
                                    .px_2()
                                    .pb_1()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(theme.muted_foreground)
                                    .child(title),
                            )
                            .children(items.iter().copied().map(|label| {
                                div()
                                    .id(label)
                                    .px_2()
                                    .py_1()
                                    .text_sm()
                                    .rounded_md()
                                    .map(|row| {
                                        if label == "Appearance" {
                                            row.bg(theme.sidebar_accent)
                                        } else {
                                            row.hover(|row| {
                                                row.bg(theme.sidebar_accent.opacity(0.5))
                                                    .text_color(theme.foreground)
                                            })
                                        }
                                    })
                                    .child(label)
                            }))
                    })),
            )
            .child(
                div()
                    .flex_none()
                    .border_t_1()
                    .border_color(theme.sidebar_border)
                    .p_3()
                    .child(self.sign_out.clone()),
            )
    }

    fn theme_swatch(mode: ThemeMode, focus: &FocusHandle, window: &Window, cx: &App) -> Button {
        let (id, label, color, check_color) = match mode {
            ThemeMode::Light => ("light-theme-swatch", "Light theme", white(), black()),
            ThemeMode::Dark => ("dark-theme-swatch", "Dark theme", black(), white()),
        };
        let theme = cx.theme();
        let selected = AppSettings::theme(cx) == mode;
        let border = if focus.is_focused(window) {
            theme.ring
        } else {
            theme.muted_foreground
        };

        Button::new(id)
            .text()
            .tooltip(label)
            .accessibility_label(label)
            .toggled(selected)
            .track_focus(focus)
            .child(
                div()
                    .size(px(36.))
                    .rounded_full()
                    .border_2()
                    .border_color(border)
                    .bg(color)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected, |swatch| {
                        swatch.child(Icon::new(IconName::Check).small().text_color(check_color))
                    }),
            )
            .on_click(move |_, _, cx| AppSettings::set_theme(mode, cx))
    }
}

impl Render for SettingsOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let search = window.use_keyed_state("settings-search", cx, |window, cx| {
            InputState::new(window, cx).placeholder("Search settings")
        });
        let [light_focus, dark_focus] = window
            .use_keyed_state("settings-theme-focus", cx, |_, cx| {
                [cx.focus_handle(), cx.focus_handle()]
            })
            .read(cx)
            .clone();
        let theme = cx.theme();
        let viewport = window.viewport_size();
        let margin = viewport.width.min(viewport.height) * 0.05;
        let backdrop = modal_overlay::backdrop("settings-backdrop", cx);
        let pane = div()
            .id("settings-pane")
            .flex_none()
            .flex()
            .flex_col()
            .w(viewport.width - margin * 3.)
            .h(viewport.height - margin * 3.)
            .rounded_lg()
            .overflow_hidden()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .text_color(theme.foreground)
            .occlude()
            .child(
                h_flex()
                    .h_12()
                    .flex_none()
                    .px_4()
                    .justify_between()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().font_semibold().child("Settings"))
                    .child(
                        Button::new("close-settings")
                            .ghost()
                            .small()
                            .icon(IconName::X)
                            .tooltip("Close settings")
                            .accessibility_label("Close settings")
                            .track_focus(&self.focus)
                            .on_click(modal_overlay::dismiss_listener(cx)),
                    ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(self.sidebar(&search, cx))
                    .child(
                        v_flex()
                            .id("settings-appearance")
                            .flex_1()
                            .min_w_0()
                            .overflow_y_scroll()
                            .p_6()
                            .gap_4()
                            .child(div().text_xl().font_bold().child("Appearance"))
                            .child(
                                v_flex()
                                    .gap_3()
                                    .child(div().text_sm().font_extrabold().child("Theme"))
                                    .child(
                                        h_flex()
                                            .gap_3()
                                            .child(Self::theme_swatch(
                                                ThemeMode::Light,
                                                &light_focus,
                                                window,
                                                cx,
                                            ))
                                            .child(Self::theme_swatch(
                                                ThemeMode::Dark,
                                                &dark_focus,
                                                window,
                                                cx,
                                            )),
                                    ),
                            )
                            .child(div().flex_none().border_b_1().border_color(theme.border)),
                    ),
            );
        let focus_order = [
            self.focus.clone(),
            search.read(cx).focus_handle(cx),
            self.sign_out.read(cx).focus_handle(cx),
            light_focus,
            dark_focus,
        ];
        let cycle_focus = move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            if event.keystroke.key == "tab" {
                cx.stop_propagation();
                let current = focus_order
                    .iter()
                    .position(|focus| focus.is_focused(window))
                    .unwrap_or(0);
                let step = if event.keystroke.modifiers.shift {
                    focus_order.len() - 1
                } else {
                    1
                };
                focus_order[(current + step) % focus_order.len()].focus(window, cx);
            }
        };
        let frame = div().id("settings-overlay").on_key_down(cycle_focus);
        modal_overlay::render(frame, backdrop, pane, cx)
    }
}
