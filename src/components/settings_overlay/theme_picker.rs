use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Icon, h_flex,
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::layout::section;
use super::theme_families::{ThemeRef, families};
use crate::components::smooth_scroll::SmoothScroll;
use crate::design::button;
use crate::design::segmented::segmented;
use crate::design::surface::Tip as _;
use crate::design::tokens::{DarkTheme, LightTheme, Mode, Radius, Tokens};
use crate::settings::{AppSettings, Settings};

/// Show the inline filter input once a mode has more than this many themes.
const FILTER_THRESHOLD: usize = 6;
/// Cap the grid height and enable scrolling once a mode exceeds three rows.
const SCROLL_THRESHOLD: usize = 9;
const GRID_MAX_HEIGHT: Pixels = px(316.);

pub(super) struct OpenThemeImporter;

#[derive(Clone, PartialEq, Eq)]
struct ThemeSnapshot {
    app_mode: Mode,
    dark_theme: DarkTheme,
    light_theme: LightTheme,
    active_dark_custom: Option<String>,
    active_light_custom: Option<String>,
    custom_ids: Vec<String>,
    lemon: bool,
}

impl ThemeSnapshot {
    fn from_settings(settings: &Settings) -> Self {
        Self {
            app_mode: settings.mode(),
            dark_theme: settings.dark_theme,
            light_theme: settings.light_theme,
            active_dark_custom: settings.active_dark_custom.clone(),
            active_light_custom: settings.active_light_custom.clone(),
            custom_ids: settings
                .custom_themes
                .iter()
                .map(|t| t.id.clone())
                .collect(),
            lemon: settings.lemon,
        }
    }
}

pub(super) struct ThemePicker {
    mode: Mode,
    snapshot: ThemeSnapshot,
    search: Entity<InputState>,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<OpenThemeImporter> for ThemePicker {}

struct ThemeCard {
    title: SharedString,
    theme: ThemeRef,
    swatches: [Hsla; 4],
    removable_id: Option<String>,
}

impl ThemePicker {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let snapshot = ThemeSnapshot::from_settings(AppSettings::get(cx));
        let mode = snapshot.app_mode;
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter themes"));
        let subscriptions = [
            cx.subscribe(&search, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.scroll.set_offset(point(px(0.), px(0.)));
                    cx.notify();
                }
            }),
            cx.observe_global::<AppSettings>(|this, cx| {
                let next = ThemeSnapshot::from_settings(AppSettings::get(cx));
                if next == this.snapshot {
                    return;
                }
                if next.app_mode != this.snapshot.app_mode {
                    this.mode = next.app_mode;
                }
                this.snapshot = next;
                cx.notify();
            }),
        ];
        Self {
            mode,
            snapshot,
            search,
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_lowercase()
    }

    fn cards(&self, cx: &App) -> Vec<ThemeCard> {
        let settings = AppSettings::get(cx);
        let mut out = Vec::new();
        for family in families(settings) {
            for variant in family.variants(self.mode) {
                let removable_id = match &variant.theme {
                    ThemeRef::Custom { id, .. } => Some(id.clone()),
                    ThemeRef::Dark(_) | ThemeRef::Light(_) => None,
                };
                out.push(ThemeCard {
                    title: family.title(variant),
                    theme: variant.theme.clone(),
                    swatches: variant.swatches,
                    removable_id,
                });
            }
        }
        out
    }

    fn render_card(
        &self,
        index: usize,
        card: ThemeCard,
        active: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = Tokens::get(cx);
        let (ink, muted, faint, accent, danger, hover, hairline) = (
            t.ink,
            t.ink_muted,
            t.ink_faint,
            t.accent,
            t.danger,
            t.hover,
            t.hairline,
        );
        let [win_bg, sheet_bg, theme_ink, theme_accent] = card.swatches;
        let group: SharedString = format!("theme-card-{index}").into();
        let theme = card.theme;
        let label = card.title;
        let debug_name = label.clone();

        let preview = h_flex()
            .m(px(6.))
            .mb_0()
            .h(px(52.))
            .p(px(5.))
            .gap(px(5.))
            .rounded(t.radius(Radius::Chip))
            .bg(win_bg)
            .border_1()
            .border_color(theme_ink.opacity(0.08))
            .overflow_hidden()
            .child(
                v_flex()
                    .w(px(22.))
                    .h_full()
                    .flex_none()
                    .pt(px(2.))
                    .gap(px(4.))
                    .child(div().w(px(16.)).h(px(5.)).rounded_full().bg(theme_accent))
                    .child(
                        div()
                            .w(px(18.))
                            .h(px(3.5))
                            .rounded_full()
                            .bg(theme_ink.opacity(0.24)),
                    )
                    .child(
                        div()
                            .w(px(13.))
                            .h(px(3.5))
                            .rounded_full()
                            .bg(theme_ink.opacity(0.16)),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .p(px(6.))
                    .gap(px(6.))
                    .justify_center()
                    .rounded(t.radius(Radius::Chip))
                    .bg(sheet_bg)
                    .child(
                        h_flex()
                            .gap(px(5.))
                            .items_center()
                            .child(
                                div()
                                    .size(px(9.))
                                    .flex_none()
                                    .rounded(t.radius_within(Radius::Chip, 2.))
                                    .bg(theme_accent),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .w(px(36.))
                                            .h(px(3.5))
                                            .rounded_full()
                                            .bg(theme_ink.opacity(0.65)),
                                    )
                                    .child(
                                        div()
                                            .w(px(58.))
                                            .max_w_full()
                                            .h(px(3.))
                                            .rounded_full()
                                            .bg(theme_ink.opacity(0.24)),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(5.))
                            .items_center()
                            .child(
                                div()
                                    .size(px(9.))
                                    .flex_none()
                                    .rounded(t.radius_within(Radius::Chip, 2.))
                                    .bg(theme_ink.opacity(0.22)),
                            )
                            .child(
                                div()
                                    .w(px(46.))
                                    .max_w_full()
                                    .h(px(3.))
                                    .rounded_full()
                                    .bg(theme_ink.opacity(0.28)),
                            ),
                    ),
            );

        let remove_button = card.removable_id.map(|id| {
            div()
                .id(("remove-theme", index))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(20.))
                .rounded(t.radius(Radius::Chip))
                .text_color(faint)
                .invisible()
                .group_hover(group.clone(), |s| s.visible())
                .hover(move |s| s.bg(danger.opacity(0.14)).text_color(danger))
                .tip("Remove theme")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let id = id.clone();
                    AppSettings::update(cx, |s| s.remove_custom_theme(&id));
                })
                .child(Icon::new(IconName::Trash).size(px(11.)))
        });

        let footer = h_flex()
            .w_full()
            .px(px(9.))
            .py(px(7.))
            .gap(px(6.))
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if active { ink } else { muted })
                    .child(label),
            )
            .child(
                h_flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .children(remove_button)
                    .when(active, |el| {
                        el.child(Icon::new(IconName::Check).size(px(13.)).text_color(accent))
                    }),
            );

        let card_el = v_flex()
            .id(("theme-card", index))
            .debug_selector(move || format!("theme-card-{debug_name}"))
            .group(group)
            .min_w_0()
            .rounded(t.radius(Radius::Control))
            .border_1()
            .overflow_hidden()
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                let theme = theme.clone();
                AppSettings::update(cx, |s| theme.apply(s));
            })
            .child(preview)
            .child(footer);

        if active {
            let tint = accent.opacity(if t.is_dark() { 0.10 } else { 0.08 });
            card_el
                .bg(tint)
                .border_color(accent)
                .shadow(t.capsule_shadow())
        } else {
            card_el
                .bg(t.well)
                .border_color(hairline)
                .hover(move |s| s.bg(hover).border_color(faint.opacity(0.45)))
        }
    }
}

impl Render for ThemePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let settings = AppSettings::get(cx);
        let active = ThemeRef::active(settings, self.mode);
        let all_cards = self.cards(cx);
        let total = all_cards.len();
        let query = self.query(cx);
        let show_filter = total > FILTER_THRESHOLD || !query.is_empty();
        let cards: Vec<ThemeCard> = if query.is_empty() {
            all_cards
        } else {
            all_cards
                .into_iter()
                .filter(|card| {
                    let lower = card.title.to_lowercase();
                    query.split_whitespace().all(|word| lower.contains(word))
                })
                .collect()
        };

        let picker = cx.entity().downgrade();
        let mode_picker = segmented(
            "theme-picker-mode",
            [(Mode::Light, "Light"), (Mode::Dark, "Dark")],
            self.mode,
        )
        .build(cx, move |mode, window, cx| {
            picker
                .update(cx, |this, cx| this.set_mode(mode, window, cx))
                .ok();
        });

        let search_focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let filter_input = show_filter.then(|| {
            h_flex()
                .w(px(164.))
                .h(px(30.))
                .px(px(8.))
                .gap(px(6.))
                .items_center()
                .rounded(t.radius(Radius::Control))
                .bg(t.well)
                .shadow(vec![t.edge()])
                .when(search_focused, |el| el.border_1().border_color(t.accent))
                .child(
                    Icon::new(IconName::Search)
                        .size(px(13.))
                        .flex_none()
                        .text_color(t.ink_muted),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&self.search).appearance(false)),
                )
        });

        let add_btn =
            button::raised_with_icon("appearance-add-theme", IconName::Plus, "Add theme", cx)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(OpenThemeImporter)));

        let header = h_flex()
            .w_full()
            .min_h(px(54.))
            .px(px(18.))
            .py(px(10.))
            .gap(px(12.))
            .items_center()
            .justify_between()
            .child(mode_picker)
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .children(filter_input)
                    .child(add_btn),
            )
            .into_any_element();

        let body = if cards.is_empty() {
            div()
                .px(px(18.))
                .py(px(20.))
                .text_size(px(12.5))
                .text_color(t.ink_muted)
                .child(format!(
                    "No matching {} themes.",
                    match self.mode {
                        Mode::Dark => "dark",
                        Mode::Light => "light",
                    }
                ))
                .into_any_element()
        } else {
            let needs_scroll = cards.len() > SCROLL_THRESHOLD;
            let grid = div().w_full().grid().grid_cols(3).gap(px(10.)).children(
                cards.into_iter().enumerate().map(|(index, card)| {
                    let is_active = card.theme == active && !settings.lemon;
                    self.render_card(index, card, is_active, cx)
                }),
            );
            if needs_scroll {
                div()
                    .p(px(14.))
                    .child(
                        div()
                            .id("theme-grid-scrollbar")
                            .relative()
                            .child(SmoothScroll::new(
                                "theme-grid-scroll",
                                &self.scroll,
                                div()
                                    .id("theme-grid-viewport")
                                    .w_full()
                                    .max_h(GRID_MAX_HEIGHT)
                                    .pr(px(6.))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.scroll)
                                    .child(grid),
                            ))
                            .vertical_scrollbar(&self.scroll),
                    )
                    .into_any_element()
            } else {
                div().p(px(14.)).child(grid).into_any_element()
            }
        };

        section(Some("Themes"), vec![header, body], cx)
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use gpui_kit::base::Root;
    use gpui_kit::{AppContext as _, Modifiers, MouseButton, TestAppContext};

    use super::ThemePicker;
    use crate::design::tokens::{DarkTheme, LightTheme, Mode};
    use crate::settings::{AppSettings, ThemeChoice};

    #[gpui_kit::test]
    fn clicking_a_card_applies_immediately_only_to_the_selected_mode(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            AppSettings::default().install(cx);
            AppSettings::update(cx, |settings| settings.dark_theme = DarkTheme::GruvboxHard);
        });
        let mut picker = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| ThemePicker::new(window, cx));
            picker = Some(view.clone());
            Root::new(view, window, cx)
        });
        let picker = picker.unwrap();
        picker.update(cx, |this, cx| {
            this.mode = Mode::Dark;
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));

        let soft = cx.debug_bounds("theme-card-Gruvbox Soft").unwrap().center();
        cx.simulate_mouse_move(soft, None, Modifiers::default());
        cx.simulate_mouse_down(soft, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(soft, MouseButton::Left, Modifiers::default());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let settings = AppSettings::get(cx);
            assert_eq!(settings.dark_theme, DarkTheme::GruvboxSoft);
            assert_eq!(settings.light_theme, LightTheme::Default);
            assert_eq!(settings.theme, ThemeChoice::System);
        });

        picker.update(cx, |this, cx| {
            this.mode = Mode::Light;
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));

        let light_hard = cx.debug_bounds("theme-card-Gruvbox Hard").unwrap().center();
        cx.simulate_mouse_move(light_hard, None, Modifiers::default());
        cx.simulate_mouse_down(light_hard, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(light_hard, MouseButton::Left, Modifiers::default());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let settings = AppSettings::get(cx);
            assert_eq!(settings.dark_theme, DarkTheme::GruvboxSoft);
            assert_eq!(settings.light_theme, LightTheme::GruvboxHard);
            assert_eq!(settings.theme, ThemeChoice::System);
        });
    }
}
