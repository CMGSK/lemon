use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Icon, Sizable as _, h_flex,
    input::{InputEvent, InputState, TextareaState},
    spinner::Spinner,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::open_vsx::{OpenVsxExtension, fetch_vsix_themes, search_open_vsx};
use crate::runtime::{RUNTIME, spawn_cancellable};
use crate::settings::AppSettings;
use lemon_components::badge::Badge;
use lemon_components::button::Button;
use lemon_components::card::section_label;
use lemon_components::control::{Tone, clickable};
use lemon_components::dialog::Dialog;
use lemon_components::dropzone::Dropzone;
use lemon_components::feedback::{EmptyState, Loading, Note, Notice};
use lemon_components::field::{TextArea, TextField};
use lemon_components::glyph::Chevron;
use lemon_components::overlay::Entrance;
use lemon_components::smooth_scroll::SmoothScroll;
use lemon_theme::tokens::{CustomTheme, Mode, Radius, TextSize, Tokens};
use lemon_theme::tokens::{import_theme_file, parse_json_themes};

const POPULAR: [&str; 4] = ["Dracula", "Catppuccin", "Nord", "Tokyo Night"];
const JSON_HEIGHT: Pixels = px(132.);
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
        let (ink, muted, faint, hover, well, edge, hairline) = (
            t.ink,
            t.ink_muted,
            t.ink_faint,
            t.hover,
            t.well,
            t.edge(),
            t.hairline,
        );
        let ctrl_r = t.radius(Radius::Control);

        let body: AnyElement = match &self.search_state {
            SearchState::Idle => return None,
            SearchState::Loading(query) => Loading::new()
                .label(format!("Searching Open VSX for “{query}”…"))
                .into_any_element(),
            SearchState::Failed(err) => div()
                .p(px(8.))
                .child(Notice::error(err.clone()))
                .into_any_element(),
            SearchState::Loaded { query, results } if results.is_empty() => {
                EmptyState::new(format!("No Open VSX themes found for “{query}”."))
                    .into_any_element()
            }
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
                        _ => div()
                            .text_color(faint)
                            .child(Chevron::new(("vsx-chevron", index), expanded, px(14.)))
                            .into_any_element(),
                    };

                    let mut card = v_flex()
                        .w_full()
                        .when(index > 0, |el| el.border_t_1().border_color(hairline))
                        .child(clickable(
                            h_flex()
                                .id(("vsx-ext", index))
                                .w_full()
                                .px(px(10.))
                                .py(px(8.))
                                .gap(px(10.))
                                .items_center()
                                .rounded(ctrl_r)
                                .hover(move |s| s.bg(hover))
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
                                                        .text_size(TextSize::Body)
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(ink)
                                                        .child(ext.display_name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .text_size(TextSize::Micro)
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
                                                    .text_size(TextSize::Caption)
                                                    .text_color(muted)
                                                    .child(ext.description.clone()),
                                            )
                                        }),
                                )
                                .child(trailing),
                            ext.display_name.clone(),
                            cx,
                            cx.listener(move |this, _, _, cx| {
                                this.toggle_extension(ext_click.clone(), cx);
                            }),
                        ));

                    if expanded {
                        let detail: AnyElement = match variant_state {
                            Some(VariantState::Loading) | None => Loading::new()
                                .label("Unpacking theme variants…")
                                .into_any_element(),
                            Some(VariantState::Failed(err)) => div()
                                .px(px(12.))
                                .pb(px(10.))
                                .child(Note::error(err.clone()))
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
                                                        .text_size(TextSize::Micro)
                                                        .text_color(faint)
                                                        .child(format!("{count} variants")),
                                                )
                                                .child(
                                                    Button::new(("vsx-add-all", index), "Add all")
                                                        .small()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.add_all_variants(
                                                                    all_themes.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        )),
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
                                                    .text_size(TextSize::Body)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(ink)
                                                    .child(theme.name.clone()),
                                            )
                                            .child(Badge::new(mode_label))
                                            .child(
                                                match installed {
                                                    true => Button::new(
                                                        ("vsx-add", index * 100 + v_idx),
                                                        "Use",
                                                    )
                                                    .icon(IconName::Check),
                                                    false => Button::new(
                                                        ("vsx-add", index * 100 + v_idx),
                                                        "Add",
                                                    )
                                                    .icon(IconName::Plus)
                                                    .primary(),
                                                }
                                                .small()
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
        let hairline = t.hairline;
        let has_json = !self.json_input.read(cx).value().trim().is_empty();
        let installed_ids: HashSet<String> = AppSettings::get(cx)
            .custom_themes
            .iter()
            .map(|theme| theme.id.clone())
            .collect();

        let popular = h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .child(section_label("Popular", cx).pr(px(4.)))
            .children(POPULAR.into_iter().enumerate().map(|(i, name)| {
                Button::new(("popular-theme", i), name)
                    .ghost()
                    .small()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.run_popular_query(name, window, cx);
                    }))
            }));

        let results_panel = self.render_search_results(&installed_ids, cx);

        let divider = h_flex()
            .w_full()
            .items_center()
            .gap(px(12.))
            .py(px(2.))
            .child(div().flex_1().h(px(1.)).bg(hairline))
            .child(section_label("Or import a file", cx))
            .child(div().flex_1().h(px(1.)).bg(hairline));

        let dropzone = Dropzone::new(
            "theme-file-dropzone",
            "Theme file",
            "Drop Lemon or VS Code .json / .vsix files",
            Button::new("theme-choose-files", "Choose files")
                .busy(self.picking_files)
                .on_click(cx.listener(|this, _, _, cx| this.choose_files(cx))),
        );

        let feedback = self.feedback.as_ref().map(|feedback| match feedback {
            Feedback::Error(message) => Notice::error(message.clone()),
            Feedback::Success(message) => Notice::new(Tone::Online, message.clone()),
        });

        let dismiss = cx.listener(|this, _: &(), _, cx| this.close(cx));
        Dialog::new(
            "theme-importer",
            "Add a theme",
            &self.focus,
            p,
            move |window, cx| dismiss(&(), window, cx),
        )
        .description("Find open-source themes from Open VSX, or bring your own.")
        .width(px(580.))
        .scroll(&self.modal_scroll)
        .on_files({
            let import = cx.listener(|this, paths: &Vec<PathBuf>, _, cx| {
                this.import_paths(paths.clone(), cx);
            });
            move |paths, window, cx| import(&paths, window, cx)
        })
        .child(TextField::search(&self.search).label("Search community themes"))
        .child(popular)
        .children(results_panel)
        .child(divider)
        .child(dropzone)
        .child(
            v_flex()
                .w_full()
                .gap(px(6.))
                .child(section_label("Theme JSON", cx).px(px(4.)))
                .child(TextArea::new(&self.json_input, "Theme JSON", JSON_HEIGHT)),
        )
        .children(feedback)
        .action(
            Button::new("theme-importer-cancel", "Cancel")
                .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
        )
        .action(
            Button::new("theme-importer-submit", "Add theme")
                .icon(IconName::Plus)
                .primary()
                .disabled(!has_json)
                .on_click(cx.listener(|this, _, _, cx| this.submit_json(cx))),
        )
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
