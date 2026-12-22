use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, h_flex, spinner::Spinner, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::open_vsx::OpenVsxExtension;
use super::{SearchState, ThemeImporter, VariantState};
use crate::settings::AppSettings;
use lemon_components::badge::Badge;
use lemon_components::button::Button;
use lemon_components::control::clickable;
use lemon_components::feedback::{EmptyState, Loading, Note, Notice};
use lemon_components::glyph::Chevron;
use lemon_components::smooth_scroll::SmoothScroll;
use lemon_theme::tokens::{CustomTheme, Mode, Radius, TextSize, Tokens};

const LIST_HEIGHT: Pixels = px(240.);
const ICON: Pixels = px(28.);

impl ThemeImporter {
    pub(super) fn render_search_results(&self, cx: &mut Context<Self>) -> Option<Div> {
        let body = match &self.search_state {
            SearchState::Idle => return None,
            SearchState::Loading => Loading::new().label("Searching…").into_any_element(),
            SearchState::Failed(error) => div()
                .p(px(8.))
                .child(Notice::error(error.clone()))
                .into_any_element(),
            SearchState::Loaded { query, results } if results.is_empty() => {
                EmptyState::new(format!("No themes match “{query}”.")).into_any_element()
            }
            SearchState::Loaded { results, .. } => {
                self.render_extensions(results, cx).into_any_element()
            }
        };
        let t = Tokens::get(cx);
        let background = if t.is_dark() {
            t.ink.opacity(0.03)
        } else {
            t.well
        };
        Some(
            div()
                .w_full()
                .rounded(t.radius(Radius::Control))
                .overflow_hidden()
                .bg(background)
                .shadow(vec![t.edge()])
                .child(body),
        )
    }

    fn render_extensions(&self, results: &[OpenVsxExtension], cx: &mut Context<Self>) -> Div {
        let rows: Vec<_> = results
            .iter()
            .enumerate()
            .map(|(index, extension)| {
                let expanded = self.expanded_ext.as_ref() == Some(&extension.id);
                v_flex()
                    .w_full()
                    .when(index > 0, |row| {
                        row.border_t_1().border_color(Tokens::get(cx).hairline)
                    })
                    .child(self.render_extension(index, extension, expanded, cx))
                    .when(expanded, |row| {
                        row.child(self.render_variants(index, extension, cx))
                    })
            })
            .collect();
        div().w_full().max_h(LIST_HEIGHT).child(SmoothScroll::new(
            "vsx-results-smooth",
            &self.results_scroll,
            div()
                .id("vsx-results-list")
                .w_full()
                .max_h(LIST_HEIGHT)
                .overflow_y_scroll()
                .track_scroll(&self.results_scroll)
                .child(v_flex().w_full().children(rows)),
        ))
    }

    fn render_extension(
        &self,
        index: usize,
        extension: &OpenVsxExtension,
        expanded: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = Tokens::get(cx);
        let hover = t.hover;
        let loading = matches!(
            self.variants.get(&extension.id),
            Some(VariantState::Loading)
        );
        let trailing = if expanded && loading {
            Spinner::new().xsmall().into_any_element()
        } else {
            div()
                .text_color(t.ink_faint)
                .child(Chevron::new(("vsx-chevron", index), expanded, px(14.)))
                .into_any_element()
        };
        let row = h_flex()
            .id(("vsx-ext", index))
            .w_full()
            .px(px(10.))
            .py(px(8.))
            .gap(px(10.))
            .items_center()
            .rounded(t.radius(Radius::Control))
            .hover(move |row| row.bg(hover))
            .child(extension_icon(extension, t))
            .child(extension_text(extension, t))
            .child(trailing);
        let clicked = extension.clone();
        clickable(
            row,
            extension.display_name.clone(),
            cx,
            cx.listener(move |this, _, _, cx| this.toggle_extension(clicked.clone(), cx)),
        )
    }

    fn render_variants(
        &self,
        index: usize,
        extension: &OpenVsxExtension,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let themes = match self.variants.get(&extension.id) {
            Some(VariantState::Loaded(themes)) => themes,
            Some(VariantState::Failed(error)) => {
                return div()
                    .px(px(12.))
                    .pb(px(10.))
                    .child(Note::error(error.clone()))
                    .into_any_element();
            }
            Some(VariantState::Loading) | None => {
                return Loading::new().label("Loading variants…").into_any_element();
            }
        };
        v_flex()
            .w_full()
            .px(px(10.))
            .pb(px(10.))
            .gap(px(6.))
            .when(themes.len() > 1, |list| {
                let id = extension.id.clone();
                let add_all = Button::new(("vsx-add-all", index), "Add all")
                    .small()
                    .on_click(cx.listener(move |this, _, _, cx| this.add_all_variants(&id, cx)));
                list.child(
                    h_flex()
                        .w_full()
                        .px(px(2.))
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(TextSize::Micro)
                                .text_color(Tokens::get(cx).ink_faint)
                                .child(format!("{} variants", themes.len())),
                        )
                        .child(add_all),
                )
            })
            .children(themes.iter().enumerate().map(|(variant, theme)| {
                render_variant(("vsx-add", index * 100 + variant).into(), theme, cx)
            }))
            .into_any_element()
    }
}

fn render_variant(id: ElementId, theme: &CustomTheme, cx: &mut Context<ThemeImporter>) -> Div {
    let installed = AppSettings::get(cx)
        .custom_themes
        .iter()
        .any(|own| own.id == theme.id);
    let button = if installed {
        Button::new(id, "Use").icon(IconName::Check)
    } else {
        Button::new(id, "Add").icon(IconName::Plus).primary()
    };
    let picked = theme.clone();
    let button = button
        .small()
        .on_click(cx.listener(move |this, _, _, cx| this.add_variant(picked.clone(), cx)));
    let t = Tokens::get(cx);
    h_flex()
        .w_full()
        .px(px(8.))
        .py(px(6.))
        .gap(px(10.))
        .items_center()
        .rounded(t.radius(Radius::Control))
        .bg(t.well)
        .shadow(vec![t.edge()])
        .child(preview(theme, t))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(TextSize::Body)
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.ink)
                .child(theme.name.clone()),
        )
        .child(Badge::new(match theme.appearance {
            Mode::Dark => "Dark",
            Mode::Light => "Light",
        }))
        .child(button)
}

fn preview(theme: &CustomTheme, t: &Tokens) -> Div {
    let [window, sheet, _, accent] = theme.swatches();
    let inner = t.radius_within(Radius::Chip, 3.);
    h_flex()
        .flex_none()
        .w(px(40.))
        .h(px(22.))
        .p(px(3.))
        .gap(px(3.))
        .rounded(t.radius(Radius::Chip))
        .bg(window)
        .shadow(vec![t.edge()])
        .child(
            div()
                .w(px(10.))
                .h_full()
                .rounded(inner)
                .bg(sheet)
                .opacity(0.65),
        )
        .child(
            h_flex()
                .flex_1()
                .h_full()
                .px(px(3.))
                .items_center()
                .justify_end()
                .rounded(inner)
                .bg(sheet)
                .child(div().size(px(6.)).rounded_full().bg(accent)),
        )
}

fn extension_icon(extension: &OpenVsxExtension, t: &Tokens) -> AnyElement {
    let radius = t.radius(Radius::Chip);
    match &extension.icon_url {
        Some(url) => img(url.clone())
            .size(ICON)
            .rounded(radius)
            .object_fit(ObjectFit::Cover)
            .flex_none()
            .into_any_element(),
        None => div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(ICON)
            .rounded(radius)
            .bg(t.well)
            .child(
                Icon::new(IconName::Palette)
                    .size(px(14.))
                    .text_color(t.ink_muted),
            )
            .into_any_element(),
    }
}

fn extension_text(extension: &OpenVsxExtension, t: &Tokens) -> Div {
    let title = h_flex()
        .items_baseline()
        .gap(px(6.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(TextSize::Body)
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.ink)
                .child(extension.display_name.clone()),
        )
        .child(
            div()
                .flex_none()
                .text_size(TextSize::Micro)
                .text_color(t.ink_faint)
                .child(format!(
                    "{} · {}",
                    extension.namespace,
                    format_downloads(extension.download_count)
                )),
        );
    v_flex().flex_1().min_w_0().gap(px(1.)).child(title).when(
        !extension.description.is_empty(),
        |text| {
            text.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(TextSize::Caption)
                    .text_color(t.ink_muted)
                    .child(extension.description.clone()),
            )
        },
    )
}

fn format_downloads(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{:.1}M", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{}K", count / 1_000)
    } else {
        count.to_string()
    }
}
