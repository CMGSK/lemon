//! The Emoji page of community settings: upload images or import from 7TV,
//! then rename or remove the community's emoji.

mod drafts;
mod import;
mod library;
mod prepare;
mod preview;

use std::path::PathBuf;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::{EmojiLimits, GuildEmoji, Session, UserId, valid_emoji_name};
use crate::components::server_emotes::GuildEmotes;
use crate::components::seven_tv::{self, Emote, Sort};
use crate::runtime::spawn_request;

const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

/// An emoji waiting to be added, with the name it will get.
struct Draft {
    key: usize,
    source: Source,
    name: Entity<InputState>,
    error: Option<String>,
}

#[derive(Clone)]
enum Source {
    File(PathBuf),
    SevenTv(Emote),
}

/// The library row being changed: renamed in place, or asked to confirm its
/// removal.
enum RowEdit {
    Rename {
        id: String,
        name: Entity<InputState>,
        _enter: Subscription,
    },
    Remove {
        id: String,
    },
}

impl RowEdit {
    fn id(&self) -> &str {
        match self {
            Self::Rename { id, .. } | Self::Remove { id } => id,
        }
    }
}

/// Who may do what here: `create` changes your own emoji, `manage` changes
/// everyone's, and either one may add emoji by upload or from 7TV.
#[derive(Clone, Copy)]
pub(in crate::components) struct Access {
    pub create: bool,
    pub manage: bool,
}

impl Access {
    fn can_add(self) -> bool {
        self.create || self.manage
    }
}

pub(in crate::components) struct EmojiPage {
    guild: Entity<GuildEmotes>,
    session: Session,
    me: UserId,
    access: Access,
    limits: EmojiLimits,
    filter: Entity<InputState>,
    search: Entity<InputState>,
    sort: Sort,
    found: Vec<Emote>,
    searching: Option<Task<()>>,
    search_notice: Option<String>,
    drafts: Vec<Draft>,
    next_key: usize,
    picking: Option<Task<()>>,
    uploading: Option<Task<()>>,
    upload_notice: Option<String>,
    row_edit: Option<RowEdit>,
    row_request: Option<Task<()>>,
    row_error: Option<String>,
    _subscriptions: [Subscription; 3],
}

impl EmojiPage {
    pub(in crate::components) fn new(
        guild: Entity<GuildEmotes>,
        session: Session,
        me: UserId,
        access: Access,
        limits: EmojiLimits,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search emoji"));
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search 7TV or paste an emote or set link")
        });
        let subscriptions = [
            cx.observe(&guild, |_, _, cx| cx.notify()),
            cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &search,
                window,
                |this, search, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.search_seven_tv(window, cx),
                    InputEvent::Change if search.read(cx).value().trim().is_empty() => {
                        this.found.clear();
                        this.search_notice = None;
                        this.searching = None;
                        cx.notify();
                    }
                    _ => {}
                },
            ),
        ];
        Self {
            guild,
            session,
            me,
            access,
            limits,
            filter,
            search,
            sort: Sort::default(),
            found: Vec::new(),
            searching: None,
            search_notice: None,
            drafts: Vec::new(),
            next_key: 0,
            picking: None,
            uploading: None,
            upload_notice: None,
            row_edit: None,
            row_request: None,
            row_error: None,
            _subscriptions: subscriptions,
        }
    }

    fn can_edit(&self, emoji: &GuildEmoji) -> bool {
        self.access.manage
            || (self.access.create && emoji.user.as_ref().is_some_and(|user| user.id == self.me))
    }

    fn free_slots(&self, cx: &App) -> usize {
        self.limits
            .slots
            .saturating_sub(self.guild.read(cx).emojis.len())
    }

    // Adding

    fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picking.is_some() {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add emoji".into()),
        });
        self.picking = Some(cx.spawn_in(window, async move |this, cx| {
            let picked = paths.await.ok().and_then(Result::ok).flatten();
            this.update_in(cx, |this, window, cx| {
                this.picking = None;
                match picked {
                    Some(paths) => this.add_files(paths, window, cx),
                    None => cx.notify(),
                }
            })
            .ok();
        }));
    }

    fn add_files(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let (images, others): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| IMAGE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        });
        self.upload_notice = (!others.is_empty())
            .then(|| "Only PNG, JPEG, GIF and WebP images can be emoji.".into());
        for path in images {
            self.add_draft(Source::File(path), window, cx);
        }
        cx.notify();
    }

    fn add_emote(&mut self, emote: Emote, window: &mut Window, cx: &mut Context<Self>) {
        self.add_draft(Source::SevenTv(emote), window, cx);
        cx.notify();
    }

    fn add_draft(&mut self, source: Source, window: &mut Window, cx: &mut Context<Self>) {
        if self.drafted(&source) {
            return;
        }
        let value = prepare::name_from(match &source {
            Source::File(path) => path.file_stem().and_then(|s| s.to_str()).unwrap_or("emoji"),
            Source::SevenTv(emote) => &emote.name,
        });
        let name = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("emoji_name");
            input.set_value(value, window, cx);
            input
        });
        self.drafts.push(Draft {
            key: self.next_key,
            source,
            name,
            error: None,
        });
        self.next_key += 1;
    }

    fn drafted(&self, source: &Source) -> bool {
        self.drafts
            .iter()
            .any(|draft| match (&draft.source, source) {
                (Source::File(a), Source::File(b)) => a == b,
                (Source::SevenTv(a), Source::SevenTv(b)) => a.id == b.id,
                _ => false,
            })
    }

    fn remove_draft(&mut self, key: usize, cx: &mut Context<Self>) {
        self.drafts.retain(|draft| draft.key != key);
        cx.notify();
    }

    fn search_seven_tv(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search.read(cx).value().trim().to_owned();
        if query.is_empty() {
            return;
        }
        self.search_notice = None;
        self.found.clear();
        let searched = query.clone();
        let sort = self.sort;
        self.searching = Some(spawn_request(
            window,
            cx,
            async move { seven_tv::lookup(&query, sort).await },
            move |this, result, window, cx| {
                this.searching = None;
                if this.search.read(cx).value().trim() != searched {
                    return;
                }
                match result {
                    Ok(emotes) if emotes.is_empty() => {
                        this.search_notice = Some("Nothing on 7TV matches that.".into());
                    }
                    // A link to one emote is a choice already made.
                    Ok(mut emotes) if emotes.len() == 1 && searched.contains("://") => {
                        this.add_emote(emotes.remove(0), window, cx);
                        this.search
                            .update(cx, |search, cx| search.set_value("", window, cx));
                    }
                    Ok(emotes) => this.found = emotes,
                    Err(error) => this.search_notice = Some(error.to_string()),
                }
                cx.notify();
            },
        ));
        cx.notify();
    }

    /// Ranks the next search this way, and the current one again.
    fn set_sort(&mut self, sort: Sort, window: &mut Window, cx: &mut Context<Self>) {
        if self.sort == sort {
            return;
        }
        self.sort = sort;
        self.search_seven_tv(window, cx);
        cx.notify();
    }

    fn add_all_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for emote in self.found.clone() {
            self.add_draft(Source::SevenTv(emote), window, cx);
        }
        cx.notify();
    }

    /// Why `name` can't be used, leaving out the emoji or draft it belongs to.
    fn name_problem(
        &self,
        name: &str,
        emoji: Option<&str>,
        draft: Option<usize>,
        cx: &App,
    ) -> Option<&'static str> {
        if !valid_emoji_name(name) {
            return Some("Use 2–32 letters, numbers or underscores.");
        }
        let taken = self.guild.read(cx).emojis.iter().any(|existing| {
            Some(existing.id.as_str()) != emoji && existing.name.eq_ignore_ascii_case(name)
        }) || self.drafts.iter().any(|other| {
            Some(other.key) != draft
                && other
                    .name
                    .read(cx)
                    .value()
                    .trim()
                    .eq_ignore_ascii_case(name)
        });
        taken.then_some("Another emoji already has this name.")
    }

    fn upload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.uploading.is_some() || self.drafts.is_empty() {
            return;
        }
        let mut jobs = Vec::new();
        let mut blocked = false;
        for index in 0..self.drafts.len() {
            let draft = &self.drafts[index];
            let name = draft.name.read(cx).value().trim().to_owned();
            let problem = self.name_problem(&name, None, Some(draft.key), cx);
            blocked |= problem.is_some();
            jobs.push((draft.key, name, draft.source.clone()));
            self.drafts[index].error = problem.map(Into::into);
        }
        let free = self.free_slots(cx);
        self.upload_notice = (jobs.len() > free).then(|| {
            format!("Only {free} emoji slots are free. Remove some drafts or emoji first.")
        });
        if blocked || jobs.len() > free {
            cx.notify();
            return;
        }
        let (session, guild) = (self.session.clone(), self.guild.read(cx).id.clone());
        let max_bytes = self.limits.max_bytes;
        self.uploading = Some(spawn_request(
            window,
            cx,
            async move {
                let mut outcomes = Vec::with_capacity(jobs.len());
                for (key, name, source) in jobs {
                    let result = async {
                        let upload = match &source {
                            Source::File(path) => prepare::file(path, max_bytes).await?,
                            Source::SevenTv(emote) => {
                                let (mime, bytes) = emote.download(max_bytes).await?;
                                prepare::Upload { mime, bytes }
                            }
                        };
                        session
                            .create_guild_emoji(&guild, &name, upload.mime, &upload.bytes)
                            .await
                    }
                    .await;
                    outcomes.push((key, result.map(|_| ()).map_err(|error| error.to_string())));
                }
                Ok(outcomes)
            },
            |this, result: crate::api::Result<Vec<(usize, Result<(), String>)>>, window, cx| {
                this.uploading = None;
                let outcomes = result.unwrap_or_default();
                let added = outcomes.iter().filter(|(_, result)| result.is_ok()).count();
                for (key, result) in outcomes {
                    match result {
                        Ok(()) => this.drafts.retain(|draft| draft.key != key),
                        Err(error) => {
                            if let Some(draft) = this.drafts.iter_mut().find(|d| d.key == key) {
                                draft.error = Some(error);
                            }
                        }
                    }
                }
                this.upload_notice = match (added, this.drafts.is_empty()) {
                    (0, _) => None,
                    (1, true) => Some("Emoji added.".into()),
                    (n, true) => Some(format!("{n} emoji added.")),
                    (n, false) => Some(format!("{n} added. Fix the rest and try again.")),
                };
                let session = this.session.clone();
                this.guild
                    .update(cx, |guild, cx| guild.reload(session, window, cx));
                cx.notify();
            },
        ));
        cx.notify();
    }

    // Changing

    fn start_rename(&mut self, emoji: &GuildEmoji, window: &mut Window, cx: &mut Context<Self>) {
        let value = emoji.name.clone();
        let name = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(value, window, cx);
            input
        });
        name.read(cx).focus_handle(cx).focus(window, cx);
        let enter = cx.subscribe_in(&name, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save_rename(window, cx);
            }
        });
        self.row_error = None;
        self.row_edit = Some(RowEdit::Rename {
            id: emoji.id.clone(),
            name,
            _enter: enter,
        });
        cx.notify();
    }

    fn ask_remove(&mut self, emoji: &GuildEmoji, cx: &mut Context<Self>) {
        self.row_error = None;
        self.row_edit = Some(RowEdit::Remove {
            id: emoji.id.clone(),
        });
        cx.notify();
    }

    fn cancel_row(&mut self, cx: &mut Context<Self>) {
        self.row_edit = None;
        self.row_error = None;
        self.row_request = None;
        cx.notify();
    }

    fn save_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(RowEdit::Rename { id, name, .. }) = &self.row_edit else {
            return;
        };
        if self.row_request.is_some() {
            return;
        }
        let (id, name) = (id.clone(), name.read(cx).value().trim().to_owned());
        if self
            .guild
            .read(cx)
            .emojis
            .iter()
            .any(|emoji| emoji.id == id && emoji.name == name)
        {
            return self.cancel_row(cx);
        }
        if let Some(problem) = self.name_problem(&name, Some(&id), None, cx) {
            self.row_error = Some(problem.into());
            return cx.notify();
        }
        let (session, guild) = (self.session.clone(), self.guild.read(cx).id.clone());
        self.row_request = Some(spawn_request(
            window,
            cx,
            async move { session.rename_guild_emoji(&guild, &id, &name).await },
            |this, result, window, cx| this.row_done(result.map(|_| ()), window, cx),
        ));
        cx.notify();
    }

    fn confirm_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(RowEdit::Remove { id }) = &self.row_edit else {
            return;
        };
        if self.row_request.is_some() {
            return;
        }
        let (session, guild, id) = (
            self.session.clone(),
            self.guild.read(cx).id.clone(),
            id.clone(),
        );
        self.row_request = Some(spawn_request(
            window,
            cx,
            async move { session.delete_guild_emoji(&guild, &id).await },
            |this, result, window, cx| this.row_done(result, window, cx),
        ));
        cx.notify();
    }

    fn row_done(
        &mut self,
        result: crate::api::Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.row_request = None;
        match result {
            Ok(()) => {
                self.row_edit = None;
                self.row_error = None;
                let session = self.session.clone();
                self.guild
                    .update(cx, |guild, cx| guild.reload(session, window, cx));
            }
            Err(error) => self.row_error = Some(error.to_string()),
        }
        cx.notify();
    }
}

impl Render for EmojiPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut cards = Vec::new();
        if self.access.can_add() {
            cards.push(import::upload_card(self, cx));
            cards.push(import::seven_tv_card(self, window, cx));
            if !self.drafts.is_empty() {
                cards.push(drafts::card(self, window, cx));
            }
        }
        cards.push(library::card(self, cx));
        v_flex()
            .id("community-emoji")
            .w_full()
            .gap(px(18.))
            .when(self.access.can_add(), |page| {
                page.on_drop(cx.listener(|this, dropped: &ExternalPaths, window, cx| {
                    this.add_files(dropped.paths().to_vec(), window, cx);
                }))
            })
            .children(cards)
    }
}
