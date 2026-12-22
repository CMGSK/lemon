mod open_vsx;
mod results;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    h_flex,
    input::{InputEvent, InputState, TextareaState},
    v_flex,
};
use gpui_kit::*;

use self::open_vsx::{OpenVsxExtension, fetch_vsix_themes, search_open_vsx};
use crate::files::{FileFilter, FilePicker};
use crate::runtime::{RUNTIME, spawn_cancellable};
use crate::settings::AppSettings;
use lemon_components::button::Button;
use lemon_components::card::section_label;
use lemon_components::control::Tone;
use lemon_components::dialog::Dialog;
use lemon_components::dropzone::Dropzone;
use lemon_components::feedback::Notice;
use lemon_components::field::{TextArea, TextField};
use lemon_components::overlay::Appear;
use lemon_theme::motion;
use lemon_theme::tokens::{CustomTheme, Tokens};
use lemon_theme::tokens::{import_theme_file, parse_json_themes};

const POPULAR: [&str; 4] = ["Dracula", "Catppuccin", "Nord", "Tokyo Night"];
const JSON_HEIGHT: Pixels = px(132.);
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(280);
const JSON_PLACEHOLDER: &str = "{\n  \"version\": 1,\n  \"name\": \"Rosewood\",\n  \"appearance\": \"light\",\n  \"colors\": { ... }\n}";

pub(super) struct ThemeImporterClosed;

enum SearchState {
    Idle,
    Loading,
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
    appear: Appear,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<ThemeImporterClosed> for ThemeImporter {}

impl ThemeImporter {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search Open VSX"));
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
            appear: Appear::new(motion::STANDARD, cx),
            _subscriptions: [search_sub, json_sub, settings_sub],
        }
    }

    pub(super) fn appear(&self) -> &Appear {
        &self.appear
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
        self.search_state = SearchState::Loading;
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

    fn add_all_variants(&mut self, extension: &str, cx: &mut Context<Self>) {
        let Some(VariantState::Loaded(themes)) = self.variants.get(extension) else {
            return;
        };
        let count = themes.len();
        install_themes(themes.clone(), cx);
        self.feedback = Some(Feedback::Success(format!("Added {count} themes.")));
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
                    this.feedback = Some(Feedback::Error(
                        errors
                            .into_iter()
                            .next()
                            .unwrap_or_else(|| "No themes in those files.".into()),
                    ));
                    cx.notify();
                    return;
                }

                install_themes(imported, cx);
                if let Some(first_err) = errors.into_iter().next() {
                    this.feedback = Some(Feedback::Error(format!(
                        "Couldn't import every file: {first_err}"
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
                .spawn(THEME_FILES.pick())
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
            self.feedback = Some(Feedback::Error("Paste a theme first.".into()));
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
}

impl Render for ThemeImporter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.appear.progress(window, cx);
        let t = Tokens::get(cx);
        let hairline = t.hairline;
        let has_json = !self.json_input.read(cx).value().trim().is_empty();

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

        let results_panel = self.render_search_results(cx);

        let divider = h_flex()
            .w_full()
            .items_center()
            .gap(px(12.))
            .py(px(2.))
            .child(div().flex_1().h(px(1.)).bg(hairline))
            .child(section_label("Or bring your own", cx))
            .child(div().flex_1().h(px(1.)).bg(hairline));

        let dropzone = Dropzone::new(
            "theme-file-dropzone",
            "Drop a theme file here",
            "Lemon or VS Code, .json or .vsix",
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
            "Add theme",
            &self.focus,
            p,
            move |window, cx| dismiss(&(), window, cx),
        )
        .closing(self.appear.leaving())
        .width(px(580.))
        .scroll(&self.modal_scroll)
        .on_files({
            let import = cx.listener(|this, paths: &Vec<PathBuf>, _, cx| {
                this.import_paths(paths.clone(), cx);
            });
            move |paths, window, cx| import(&paths, window, cx)
        })
        .child(TextField::search(&self.search).label("Search Open VSX"))
        .child(popular)
        .children(results_panel)
        .child(divider)
        .child(dropzone)
        .child(
            v_flex()
                .w_full()
                .gap(px(6.))
                .child(section_label("Or paste JSON", cx).px(px(4.)))
                .child(TextArea::new(&self.json_input, "Theme JSON", JSON_HEIGHT)),
        )
        .children(feedback)
        .action(
            Button::new("theme-importer-close", "Close")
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

const THEME_FILES: FilePicker = FilePicker {
    title: "Import Theme",
    accept: "Import",
    filter: Some(FileFilter {
        name: "Theme files (*.json, *.vsix)",
        mime_types: &[],
        globs: &["*.json", "*.vsix"],
    }),
};
