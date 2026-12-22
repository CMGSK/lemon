use gpui_kit::assets::IconName;
use gpui_kit::component::{
    h_flex,
    input::{InputEvent, InputState},
    scroll::ScrollableElement as _,
};
use gpui_kit::*;

use super::theme_card::ThemeCard;
use super::theme_families::{ThemeRef, families};
use crate::settings::{AppSettings, Settings, ThemeChoice};
use lemon_components::button::Button;
use lemon_components::card::{Card, SettingRow, card_row, section_label};
use lemon_components::choice::Segmented;
use lemon_components::feedback::EmptyState;
use lemon_components::field::TextField;
use lemon_components::smooth_scroll::SmoothScroll;
use lemon_theme::tokens::{DarkTheme, LightTheme, Mode};

const FILTER_THRESHOLD: usize = 6;
const SCROLL_THRESHOLD: usize = 9;
const GRID_MAX_HEIGHT: Pixels = px(316.);

pub(super) struct OpenThemeImporter;

#[derive(Clone, PartialEq, Eq)]
struct ThemeSnapshot {
    choice: ThemeChoice,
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
            choice: settings.theme,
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

impl ThemePicker {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let snapshot = ThemeSnapshot::from_settings(AppSettings::get(cx));
        let mode = snapshot.app_mode;
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search themes"));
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
                if (next.choice, next.app_mode) != (this.snapshot.choice, this.snapshot.app_mode) {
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
        let active = ThemeRef::active(settings, self.mode);
        families(settings)
            .iter()
            .flat_map(|family| {
                let variants = family.variants(self.mode);
                variants
                    .iter()
                    .map(move |variant| (family.title(variant), variant))
            })
            .enumerate()
            .map(|(index, (title, variant))| ThemeCard {
                index,
                title,
                theme: variant.theme.clone(),
                swatches: variant.swatches,
                active: variant.theme == active && !settings.lemon,
            })
            .collect()
    }
}

impl Render for ThemePicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = AppSettings::get(cx);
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
        let shown = match settings.theme {
            ThemeChoice::System => Segmented::new(
                "theme-picker-mode",
                [(Mode::Light, "Light"), (Mode::Dark, "Dark")],
                self.mode,
            )
            .on_select(move |mode, window, cx| {
                picker
                    .update(cx, |this, cx| this.set_mode(mode, window, cx))
                    .ok();
            })
            .into_any_element(),
            ThemeChoice::Light => section_label("Light themes", cx).into_any_element(),
            ThemeChoice::Dark => section_label("Dark themes", cx).into_any_element(),
        };

        let filter_input = show_filter.then(|| {
            div()
                .w(px(172.))
                .child(TextField::search(&self.search).label("Search themes"))
        });

        let add_btn = Button::new("appearance-add-theme", "Add theme")
            .icon(IconName::Plus)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(OpenThemeImporter)));

        let header = card_row().child(
            h_flex()
                .w_full()
                .gap(px(12.))
                .items_center()
                .justify_between()
                .child(shown)
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(8.))
                        .children(filter_input)
                        .child(add_btn),
                ),
        );

        let body = if cards.is_empty() {
            EmptyState::new(format!(
                "No {} themes match your search.",
                match self.mode {
                    Mode::Dark => "dark",
                    Mode::Light => "light",
                }
            ))
            .into_any_element()
        } else {
            let needs_scroll = cards.len() > SCROLL_THRESHOLD;
            let grid = div()
                .w_full()
                .grid()
                .grid_cols(3)
                .gap(px(10.))
                .children(cards);
            if needs_scroll {
                card_row()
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
                card_row().child(grid).into_any_element()
            }
        };

        Card::new()
            .title("Theme")
            .row(SettingRow::new("Mode", mode_choice(settings.theme)))
            .row(header)
            .row(body)
    }
}

fn mode_choice(chosen: ThemeChoice) -> Segmented<ThemeChoice> {
    Segmented::new(
        "settings-theme-mode",
        [
            (ThemeChoice::System, "System"),
            (ThemeChoice::Light, "Light"),
            (ThemeChoice::Dark, "Dark"),
        ],
        chosen,
    )
    .on_select(|mode, _, cx| {
        AppSettings::update(cx, |s| {
            s.theme = mode;
            s.lemon = false;
        });
    })
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use gpui_kit::base::Root;
    use gpui_kit::{AppContext as _, Modifiers, MouseButton, TestAppContext};

    use super::ThemePicker;
    use crate::settings::{AppSettings, ThemeChoice};
    use lemon_theme::tokens::{DarkTheme, LightTheme, Mode};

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
