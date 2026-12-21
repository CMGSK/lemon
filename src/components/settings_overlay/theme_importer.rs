use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, FocusTrapElement as _, Icon, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    spinner::Spinner,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::open_vsx::{OpenVsxExtension, fetch_vsix_themes, search_open_vsx};
use crate::runtime::{RUNTIME, spawn_cancellable};
use crate::settings::AppSettings;
use lemon_components::modal_overlay::Entrance;
use lemon_components::smooth_scroll::SmoothScroll;
use lemon_theme::controls::button;
use lemon_theme::surface::{Tip as _, icon_button, raised as raised_surface};
use lemon_theme::tokens::{CustomTheme, Mode, Radius, Tokens};
use lemon_theme::tokens::{import_theme_file, parse_json_themes};

const POPULAR: [&str; 4] = ["Dracula", "Catppuccin", "Nord", "Tokyo Night"];
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(280);
const JSON_PLACEHOLDER: &str = "{\n  \"version\": 1,\n  \"name\": \"Rosewood\",\n  \"appearance\": \"light\",\n  \"colors\": { ... }\n}";

pub(super) struct ThemeImporterClosed;

enum SearchState {
    Idle,
    Loading(String),
    Loaded {
        query: String,
        results: Vec<OpenVsxExtension>,
    },
    Failed(String),
}

enum VariantState {
    Loading,
    Loaded(Vec<CustomTheme>),
    Failed(String),
}

enum Feedback {
    Error(String),
    Success(String),
}

pub(super) struct ThemeImporter {
    focus: FocusHandle,
    search: Entity<InputState>,
    json_input: Entity<TextareaState>,
    results_scroll: ScrollHandle,
    modal_scroll: ScrollHandle,
    search_state: SearchState,
    search_task: Option<Task<()>>,
    suppress_search_change: bool,
    expanded_ext: Option<String>,
    variants: HashMap<String, VariantState>,
    variant_tasks: HashMap<String, Task<()>>,
    picking_files: bool,
    feedback: Option<Feedback>,
    entrance: Entrance,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<ThemeImporterClosed> for ThemeImporter {}

impl ThemeImporter {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search themes..."));
        let json_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(6, 9)
                .placeholder(JSON_PLACEHOLDER)
        });
        let search_sub =
            cx.subscribe_in(
                &search,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        if std::mem::take(&mut this.suppress_search_change) {
                            return;
                        }
                        let query = this.search.read(cx).value().trim().to_owned();
                        this.schedule_search(query, true, cx);
                    }
                    InputEvent::PressEnter { .. } => {
                        let query = this.search.read(cx).value().trim().to_owned();
                        this.schedule_search(query, false, cx);
                    }
                    _ => {}
                },
            );
        let json_sub = cx.subscribe(&json_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if matches!(this.feedback, Some(Feedback::Error(_))) {
                    this.feedback = None;
                }
                cx.notify();
            }
        });
        let settings_sub = cx.observe_global::<AppSettings>(|_, cx| cx.notify());

        Self {
            focus,
            search,
            json_input,
            results_scroll: ScrollHandle::new(),
            modal_scroll: ScrollHandle::new(),
            search_state: SearchState::Idle,
            search_task: None,
            suppress_search_change: false,
            expanded_ext: None,
            variants: HashMap::new(),
            variant_tasks: HashMap::new(),
            picking_files: false,
            feedback: None,
            entrance: Entrance::new(Duration::from_millis(160)),
            _subscriptions: [search_sub, json_sub, settings_sub],
        }
    }

    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |input, cx| input.focus(window, cx));
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(ThemeImporterClosed);
    }

    fn run_popular_query(
        &mut self,
        query: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.suppress_search_change = true;
        self.search
            .update(cx, |input, cx| input.set_value(query, window, cx));
        self.suppress_search_change = false;
        self.schedule_search(query.to_owned(), false, cx);
    }

    fn schedule_search(&mut self, query: String, debounce: bool, cx: &mut Context<Self>) {
        if query.is_empty() {
            self.search_task = None;
            self.search_state = SearchState::Idle;
            self.expanded_ext = None;
            cx.notify();
            return;
        }
        self.search_state = SearchState::Loading(query.clone());
        self.expanded_ext = None;
        cx.notify();

        let task = cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            }
            let query_for_req = query.clone();
            let result = spawn_cancellable(async move { search_open_vsx(&query_for_req).await })
                .await
                .unwrap_or_else(|e| Err(anyhow::anyhow!("Search task failed: {e}")));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(results) => {
                        this.search_state = SearchState::Loaded { query, results };
                    }
                    Err(err) => {
                        this.search_state = SearchState::Failed(err.to_string());
                    }
                }
                cx.notify();
            });
        });
        self.search_task = Some(task);
    }

    fn toggle_extension(&mut self, ext: OpenVsxExtension, cx: &mut Context<Self>) {
        if self.expanded_ext.as_deref() == Some(ext.id.as_str()) {
            self.expanded_ext = None;
            cx.notify();
            return;
        }
        self.expanded_ext = Some(ext.id.clone());
        if matches!(
            self.variants.get(&ext.id),
            Some(VariantState::Loaded(_) | VariantState::Loading)
        ) {
            cx.notify();
            return;
        }

        let ext_id = ext.id.clone();
        let download_url = ext.download_url.clone();
        self.variants.insert(ext_id.clone(), VariantState::Loading);
        cx.notify();

        let key = ext_id.clone();
        let task = cx.spawn(async move |this, cx| {
            let source_id = ext_id.clone();
            let result =
                spawn_cancellable(
                    async move { fetch_vsix_themes(&download_url, &source_id).await },
                )
                .await
                .unwrap_or_else(|e| Err(anyhow::anyhow!("Download failed: {e}")));
            let _ = this.update(cx, |this, cx| {
                this.variant_tasks.remove(&ext_id);
                match result {
                    Ok(themes) => {
                        this.variants.insert(ext_id, VariantState::Loaded(themes));
                    }
                    Err(err) => {
                        this.variants
                            .insert(ext_id, VariantState::Failed(err.to_string()));
                    }
                }
                cx.notify();
            });
        });
        self.variant_tasks.insert(key, task);
    }

    fn add_variant(&mut self, theme: CustomTheme, cx: &mut Context<Self>) {
        let name = theme.name.clone();
        AppSettings::update(cx, |s| s.upsert_custom_theme(theme, true));
        self.feedback = Some(Feedback::Success(format!("Applied “{name}”.")));
        cx.notify();
    }

    fn add_all_variants(&mut self, themes: Vec<CustomTheme>, cx: &mut Context<Self>) {
        if themes.is_empty() {
            return;
        }
        let count = themes.len();
        install_themes(themes, cx);
        self.feedback = Some(Feedback::Success(format!(
            "Added {count} {} and applied the matching variant.",
            if count == 1 { "theme" } else { "themes" }
        )));
        cx.notify();
    }

    fn import_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        self.picking_files = true;
        self.feedback = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let parsed = RUNTIME
                .spawn_blocking(move || {
                    let mut imported = Vec::new();
                    let mut errors = Vec::new();
                    for path in paths {
                        match import_theme_file(&path) {
                            Ok(themes) => imported.extend(themes),
                            Err(err) => errors.push(err.to_string()),
                        }
                    }
                    (imported, errors)
                })
                .await
                .unwrap_or_else(|err| (Vec::new(), vec![format!("Theme import failed: {err}")]));
            let _ = this.update(cx, |this, cx| {
                this.picking_files = false;
                let (imported, errors) = parsed;
                if imported.is_empty() {
                    this.feedback =
                        Some(Feedback::Error(errors.into_iter().next().unwrap_or_else(
                            || "No valid themes found in the selected files.".into(),
                        )));
                    cx.notify();
                    return;
                }

                install_themes(imported, cx);
                if let Some(first_err) = errors.into_iter().next() {
                    this.feedback = Some(Feedback::Error(format!(
                        "Some files couldn't be imported: {first_err}"
                    )));
                    cx.notify();
                } else {
                    this.close(cx);
                }
            });
        })
        .detach();
    }

    fn choose_files(&mut self, cx: &mut Context<Self>) {
        if self.picking_files {
            return;
        }
        self.picking_files = true;
        self.feedback = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = RUNTIME
                .spawn(async move { pick_theme_files().await })
                .await
                .unwrap_or_else(|e| Err(anyhow::anyhow!("File picker failed: {e}")));
            let _ = this.update(cx, |this, cx| {
                this.picking_files = false;
                match result {
                    Ok(paths) => this.import_paths(paths, cx),
                    Err(err) => {
                        this.feedback = Some(Feedback::Error(err.to_string()));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn submit_json(&mut self, cx: &mut Context<Self>) {
        let raw = self.json_input.read(cx).value();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            self.feedback = Some(Feedback::Error(
                "Paste a VS Code or Lemon theme JSON first.".into(),
            ));
            cx.notify();
            return;
        }
        match parse_json_themes(trimmed, None, None) {
            Ok(themes) => {
                install_themes(themes, cx);
                self.close(cx);
            }
            Err(err) => {
                self.feedback = Some(Feedback::Error(err.to_string()));
                cx.notify();
            }
        }
    }

    fn render_search_results(
        &self,
        installed_ids: &HashSet<String>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let t = Tokens::get(cx);
        let (ink, muted, faint, hover, well, online, danger, edge, hairline) = (
            t.ink,
            t.ink_muted,
            t.ink_faint,
            t.hover,
            t.well,
            t.online,
            t.danger,
            t.edge(),
            t.hairline,
        );
        let ctrl_r = t.radius(Radius::Control);

        let body: AnyElement = match &self.search_state {
            SearchState::Idle => return None,
            SearchState::Loading(query) => h_flex()
                .w_full()
                .py(px(18.))
                .justify_center()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.5))
                .text_color(muted)
                .child(Spinner::new().xsmall())
                .child(format!("Searching Open VSX for “{query}”…"))
                .into_any_element(),
            SearchState::Failed(err) => div()
                .w_full()
                .px(px(12.))
                .py(px(12.))
                .text_size(px(12.5))
                .text_color(danger)
                .child(err.clone())
                .into_any_element(),
            SearchState::Loaded { query, results } if results.is_empty() => div()
                .w_full()
                .px(px(12.))
                .py(px(16.))
                .text_size(px(12.5))
                .text_color(muted)
                .child(format!("No Open VSX themes found for “{query}”."))
                .into_any_element(),
            SearchState::Loaded { results, .. } => {
                let mut rows = Vec::with_capacity(results.len());
                for (index, ext) in results.iter().enumerate() {
                    let expanded = self.expanded_ext.as_deref() == Some(ext.id.as_str());
                    let ext_click = ext.clone();
                    let icon: AnyElement = match &ext.icon_url {
                        Some(url) => img(url.clone())
                            .size(px(28.))
                            .rounded(t.radius(Radius::Chip))
                            .object_fit(ObjectFit::Cover)
                            .flex_none()
                            .into_any_element(),
                        None => div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(28.))
                            .rounded(t.radius(Radius::Chip))
                            .bg(well)
                            .child(Icon::new(IconName::Palette).size(px(14.)).text_color(muted))
                            .into_any_element(),
                    };

                    let variant_state = self.variants.get(&ext.id);
                    let trailing: AnyElement = match variant_state {
                        Some(VariantState::Loading) if expanded => {
                            Spinner::new().xsmall().into_any_element()
                        }
                        _ => Icon::new(if expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size(px(14.))
                        .text_color(faint)
                        .into_any_element(),
                    };

                    let mut card = v_flex()
                        .w_full()
                        .when(index > 0, |el| el.border_t_1().border_color(hairline))
                        .child(
                            h_flex()
                                .id(("vsx-ext", index))
                                .w_full()
                                .px(px(10.))
                                .py(px(8.))
                                .gap(px(10.))
                                .items_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_extension(ext_click.clone(), cx);
                                }))
                                .child(icon)
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(1.))
                                        .child(
                                            h_flex()
                                                .items_baseline()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(13.))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(ink)
                                                        .child(ext.display_name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .text_size(px(11.))
                                                        .text_color(faint)
                                                        .child(format!(
                                                            "{} · {}",
                                                            ext.namespace,
                                                            format_downloads(ext.download_count)
                                                        )),
                                                ),
                                        )
                                        .when(!ext.description.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(11.5))
                                                    .text_color(muted)
                                                    .child(ext.description.clone()),
                                            )
                                        }),
                                )
                                .child(trailing),
                        );

                    if expanded {
                        let detail: AnyElement = match variant_state {
                            Some(VariantState::Loading) | None => h_flex()
                                .px(px(12.))
                                .pb(px(10.))
                                .gap(px(8.))
                                .items_center()
                                .text_size(px(12.))
                                .text_color(muted)
                                .child(Spinner::new().xsmall())
                                .child("Unpacking theme variants…")
                                .into_any_element(),
                            Some(VariantState::Failed(err)) => div()
                                .px(px(12.))
                                .pb(px(10.))
                                .text_size(px(12.))
                                .text_color(danger)
                                .child(err.clone())
                                .into_any_element(),
                            Some(VariantState::Loaded(themes)) => {
                                let all_themes = themes.clone();
                                v_flex()
                                    .w_full()
                                    .px(px(10.))
                                    .pb(px(10.))
                                    .gap(px(6.))
                                    .when(themes.len() > 1, |el| {
                                        let count = themes.len();
                                        el.child(
                                            h_flex()
                                                .w_full()
                                                .px(px(2.))
                                                .justify_between()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(faint)
                                                        .child(format!("{count} variants")),
                                                )
                                                .child(
                                                    button::raised(
                                                        ("vsx-add-all", index),
                                                        "Add all",
                                                        cx,
                                                    )
                                                    .h(px(24.))
                                                    .px(px(9.))
                                                    .text_size(px(11.5))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.add_all_variants(
                                                            all_themes.clone(),
                                                            cx,
                                                        );
                                                    })),
                                                ),
                                        )
                                    })
                                    .children(themes.iter().enumerate().map(|(v_idx, theme)| {
                                        let installed = installed_ids.contains(&theme.id);
                                        let [win_c, sheet_c, _, acc_c] = theme.swatches();
                                        let theme_pick = theme.clone();
                                        let mode_label = match theme.appearance {
                                            Mode::Dark => "Dark",
                                            Mode::Light => "Light",
                                        };
                                        h_flex()
                                            .w_full()
                                            .px(px(8.))
                                            .py(px(6.))
                                            .gap(px(10.))
                                            .items_center()
                                            .rounded(t.radius(Radius::Control))
                                            .bg(well)
                                            .shadow(vec![edge.clone()])
                                            .child(
                                                h_flex()
                                                    .flex_none()
                                                    .w(px(40.))
                                                    .h(px(22.))
                                                    .p(px(3.))
                                                    .gap(px(3.))
                                                    .rounded(t.radius(Radius::Chip))
                                                    .bg(win_c)
                                                    .shadow(vec![edge.clone()])
                                                    .child(
                                                        div()
                                                            .w(px(10.))
                                                            .h_full()
                                                            .rounded(
                                                                t.radius_within(Radius::Chip, 3.),
                                                            )
                                                            .bg(sheet_c)
                                                            .opacity(0.65),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .flex_1()
                                                            .h_full()
                                                            .px(px(3.))
                                                            .items_center()
                                                            .justify_end()
                                                            .rounded(
                                                                t.radius_within(Radius::Chip, 3.),
                                                            )
                                                            .bg(sheet_c)
                                                            .child(
                                                                div()
                                                                    .size(px(6.))
                                                                    .rounded_full()
                                                                    .bg(acc_c),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(ink)
                                                    .child(theme.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .px(px(6.))
                                                    .py(px(2.))
                                                    .rounded_full()
                                                    .bg(hover)
                                                    .text_size(px(10.5))
                                                    .text_color(muted)
                                                    .child(mode_label),
                                            )
                                            .child(
                                                if installed {
                                                    button::tinted_with_icon(
                                                        ("vsx-add", index * 100 + v_idx),
                                                        IconName::Check,
                                                        "Use",
                                                        online,
                                                        cx,
                                                    )
                                                } else {
                                                    button::primary_with_icon(
                                                        ("vsx-add", index * 100 + v_idx),
                                                        IconName::Plus,
                                                        "Add",
                                                        cx,
                                                    )
                                                }
                                                .h(px(24.))
                                                .px(px(9.))
                                                .gap(px(4.))
                                                .text_size(px(11.5))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.add_variant(theme_pick.clone(), cx);
                                                })),
                                            )
                                    }))
                                    .into_any_element()
                            }
                        };
                        card = card.child(detail);
                    }
                    rows.push(card);
                }

                div()
                    .w_full()
                    .max_h(px(240.))
                    .child(SmoothScroll::new(
                        "vsx-results-smooth",
                        &self.results_scroll,
                        div()
                            .id("vsx-results-list")
                            .w_full()
                            .max_h(px(240.))
                            .overflow_y_scroll()
                            .track_scroll(&self.results_scroll)
                            .child(v_flex().w_full().children(rows)),
                    ))
                    .into_any_element()
            }
        };

        Some(
            div()
                .w_full()
                .rounded(ctrl_r)
                .overflow_hidden()
                .bg(if t.is_dark() {
                    t.ink.opacity(0.03)
                } else {
                    t.well
                })
                .shadow(vec![edge])
                .child(body)
                .into_any_element(),
        )
    }
}

impl Render for ThemeImporter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.entrance.progress(window, cx);
        let t = Tokens::get(cx);
        let is_dark = t.is_dark();
        let (ink, muted, faint, hover, well, hairline, accent, online, danger) = (
            t.ink,
            t.ink_muted,
            t.ink_faint,
            t.hover,
            t.well,
            t.hairline,
            t.accent,
            t.online,
            t.danger,
        );
        let ctrl_r = t.radius(Radius::Control);
        let edge = t.edge();
        let mono = cx.theme().mono_font_family.clone();
        let has_json = !self.json_input.read(cx).value().trim().is_empty();
        let installed_ids: HashSet<String> = AppSettings::get(cx)
            .custom_themes
            .iter()
            .map(|theme| theme.id.clone())
            .collect();

        let viewport = window.viewport_size();
        let max_height = (viewport.height - px(96.)).max(px(360.));
        let scrim = black().opacity((if is_dark { 0.56 } else { 0.30 }) * p);

        let search_focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let search_box = h_flex()
            .h(px(38.))
            .w_full()
            .px(px(12.))
            .gap(px(8.))
            .items_center()
            .rounded(ctrl_r)
            .bg(well)
            .shadow(vec![edge.clone()])
            .when(search_focused, |el| el.border_1().border_color(accent))
            .child(
                Icon::new(IconName::Search)
                    .size(px(15.))
                    .text_color(if search_focused { accent } else { faint })
                    .flex_none(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.search).appearance(false)),
            );

        let popular_row = h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .text_size(px(12.5))
            .child(div().text_color(faint).child("Popular"))
            .children(POPULAR.into_iter().enumerate().map(|(i, name)| {
                div()
                    .id(("popular-theme", i))
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(t.radius(Radius::Chip))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ink)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_popular_query(name, window, cx);
                    }))
                    .child(name)
            }));

        let results_panel = self.render_search_results(&installed_ids, cx);

        let divider = h_flex()
            .w_full()
            .items_center()
            .gap(px(12.))
            .py(px(2.))
            .child(div().flex_1().h(px(1.)).bg(hairline))
            .child(
                div()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(faint)
                    .child("OR IMPORT A FILE"),
            )
            .child(div().flex_1().h(px(1.)).bg(hairline));

        let dropzone = h_flex()
            .id("theme-file-dropzone")
            .w_full()
            .px(px(14.))
            .py(px(12.))
            .gap(px(12.))
            .items_center()
            .justify_between()
            .rounded(ctrl_r)
            .border_1()
            .border_dashed()
            .border_color(hairline)
            .bg(if is_dark {
                ink.opacity(0.02)
            } else {
                well.opacity(0.6)
            })
            .drag_over::<ExternalPaths>(move |style, _, _, _| {
                style.border_color(accent).bg(accent.opacity(0.08))
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ink)
                            .child("Theme file"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(muted)
                            .child("Drop Lemon or VS Code .json / .vsix files"),
                    ),
            )
            .child(
                button::raised_with_icon(
                    "theme-choose-files",
                    IconName::Upload,
                    if self.picking_files {
                        "Opening…"
                    } else {
                        "Choose files"
                    },
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.choose_files(cx))),
            );

        let json_focused = self.json_input.read(cx).focus_handle(cx).is_focused(window);
        let json_section = v_flex()
            .w_full()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ink)
                    .child("Theme JSON"),
            )
            .child(
                div()
                    .w_full()
                    .p(px(10.))
                    .rounded(ctrl_r)
                    .bg(well)
                    .shadow(vec![edge])
                    .when(json_focused, |el| el.border_1().border_color(accent))
                    .font_family(mono)
                    .text_size(px(12.))
                    .child(Textarea::new(&self.json_input).appearance(false)),
            );

        let feedback = self.feedback.as_ref().map(|fb| {
            let (color, msg) = match fb {
                Feedback::Error(m) => (danger, m.clone()),
                Feedback::Success(m) => (online, m.clone()),
            };
            div()
                .w_full()
                .px(px(12.))
                .py(px(8.))
                .rounded(ctrl_r)
                .bg(color.opacity(0.14))
                .text_size(px(12.))
                .text_color(color)
                .child(msg)
        });

        let footer = h_flex()
            .w_full()
            .pt(px(4.))
            .justify_end()
            .items_center()
            .gap(px(8.))
            .child(
                button::raised("theme-importer-cancel", "Cancel", cx)
                    .h(px(34.))
                    .px(px(14.))
                    .text_size(px(13.))
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
            .child(
                button::primary_with_icon("theme-importer-submit", IconName::Plus, "Add theme", cx)
                    .h(px(34.))
                    .text_size(px(13.))
                    .when(!has_json, |btn| btn.opacity(0.55))
                    .on_click(cx.listener(|this, _, _, cx| this.submit_json(cx))),
            );

        let header = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink)
                    .child("Add a theme"),
            )
            .child(
                icon_button("close-theme-importer", IconName::Close, cx)
                    .tip("Close (Esc)")
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            );

        let body = v_flex()
            .w_full()
            .p(px(22.))
            .gap(px(14.))
            .child(header)
            .child(
                v_flex()
                    .w_full()
                    .gap(px(8.))
                    .child(
                        v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(ink)
                                    .child("Search community themes"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(muted)
                                    .child("Find open-source themes from Open VSX."),
                            ),
                    )
                    .child(search_box)
                    .child(popular_row)
                    .children(results_panel),
            )
            .child(divider)
            .child(dropzone)
            .child(json_section)
            .children(feedback)
            .child(footer);

        let dialog = raised_surface(cx)
            .id("theme-importer-dialog")
            .flex_none()
            .w(px(580.))
            .max_w(viewport.width - px(48.))
            .max_h(max_height)
            .mt(px((1. - p) * 12.))
            .opacity(p)
            .overflow_hidden()
            .text_color(ink)
            .occlude()
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, _, cx| {
                this.import_paths(dropped.paths().to_vec(), cx);
            }))
            .child(SmoothScroll::new(
                "theme-importer-smooth",
                &self.modal_scroll,
                div()
                    .id("theme-importer-scroll")
                    .w_full()
                    .max_h(max_height)
                    .overflow_y_scroll()
                    .track_scroll(&self.modal_scroll)
                    .child(body),
            ))
            .focus_trap("theme-importer", &self.focus);

        div()
            .id("theme-importer-overlay")
            .track_focus(&self.focus)
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close(cx);
                }
            }))
            .child(
                div()
                    .id("theme-importer-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(scrim)
                    .occlude()
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            )
            .child(dialog)
    }
}

fn install_themes(themes: Vec<CustomTheme>, cx: &mut App) {
    let current_mode = AppSettings::get(cx).mode();
    let pick_index = themes
        .iter()
        .position(|t| t.appearance == current_mode)
        .unwrap_or(0);
    AppSettings::update(cx, |s| {
        for (idx, theme) in themes.into_iter().enumerate() {
            s.upsert_custom_theme(theme, idx == pick_index);
        }
    });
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

#[cfg(target_os = "linux")]
async fn pick_theme_files() -> anyhow::Result<Vec<PathBuf>> {
    use anyhow::Context as _;
    use ashpd::desktop::file_chooser::{FileFilter, OpenFileRequest};

    let request = OpenFileRequest::default()
        .title("Import Theme")
        .accept_label("Import")
        .modal(true)
        .multiple(true)
        .filter(
            FileFilter::new("Theme files (*.json, *.vsix)")
                .glob("*.json")
                .glob("*.vsix"),
        )
        .send()
        .await
        .context("Couldn't open the file picker")?;
    let selection = match request.response() {
        Ok(selection) => selection,
        Err(ashpd::Error::Response(_)) => return Ok(Vec::new()),
        Err(error) => return Err(error).context("Couldn't select theme files"),
    };
    Ok(selection
        .uris()
        .iter()
        .filter_map(|uri| reqwest::Url::parse(uri.as_str()).ok()?.to_file_path().ok())
        .collect())
}

#[cfg(not(target_os = "linux"))]
async fn pick_theme_files() -> anyhow::Result<Vec<PathBuf>> {
    anyhow::bail!(
        "File picker isn't supported on this platform; drag and drop a file or paste JSON."
    )
}
