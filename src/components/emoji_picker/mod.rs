//! The emoji picker: a search, a rail of categories and a grid of emoji,
//! beside what opened it.

mod catalog;
pub mod recents;
mod search;

use gpui_kit::assets::IconName;
use gpui_kit::base::{Align, Placement, Positioner};
use gpui_kit::component::{
    Icon, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use catalog::{COLUMNS, Layout, Mark, Row, Section, Tile};

use crate::components::emoji_glyph::EmojiGlyph;
use crate::components::modal_overlay::{Entrance, OverlayCloseRequested, close_on_escape};
use crate::components::server_emotes::GuildEmotes;
use crate::components::smooth_scroll::SmoothScroll;
use crate::components::user_avatar::{AvatarSource, UserAvatar};
use crate::design::motion;
use crate::design::surface::{Tip as _, raised};
use crate::design::tokens::{Radius, Tokens};
use crate::settings::AppSettings;
use fluxer_client::Media;
use fluxer_model::ReactionEmoji;

const TILE: Pixels = px(36.);
const GLYPH: Pixels = px(24.);
const GRID_PADDING: Pixels = px(8.);
const RAIL: Pixels = px(44.);
/// Eleven tiles: room for the rail's recent picks, the community and the
/// nine groups.
const GRID_HEIGHT: Pixels = px(396.);
const GAP: Pixels = px(8.);
/// The hand the skin-tone button shows, in the chosen tone.
const TONE_SAMPLE: &str = "✋";

pub type OnPick = Box<dyn Fn(ReactionEmoji, &mut Window, &mut App)>;

/// The community whose emoji the picker offers beside the unicode ones.
pub(super) struct Server {
    pub emotes: Entity<GuildEmotes>,
    pub name: SharedString,
    pub icon: Option<SharedString>,
}

pub(super) struct EmojiPicker {
    beside: Bounds<Pixels>,
    /// True when dismissed by pressing down on what opened it, so the click
    /// that follows closes the picker instead of opening it again.
    dismissed_on_trigger: bool,
    focus: FocusHandle,
    search: Entity<InputState>,
    scroll: UniformListScrollHandle,
    sections: Vec<Section>,
    /// The categories the rail lists, kept from browsing while a search shows
    /// its results.
    rail: Vec<(SharedString, Mark)>,
    layout: Layout,
    hovered: Option<Tile>,
    tone: u8,
    on_pick: OnPick,
    server: Option<Server>,
    media: Media,
    _server_changed: Option<Subscription>,
    entrance: Entrance,
    _search_changed: Subscription,
}

impl EventEmitter<OverlayCloseRequested> for EmojiPicker {}

impl EmojiPicker {
    pub(super) fn new(
        beside: Bounds<Pixels>,
        on_pick: OnPick,
        focus: FocusHandle,
        server: Option<Server>,
        media: Media,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find an emoji"));
        search.read(cx).focus_handle(cx).focus(window, cx);
        let search_changed =
            cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
                InputEvent::Change => {
                    this.rebuild(cx);
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(first) = this.first_found(cx) {
                        this.pick(&first, window, cx);
                    }
                }
                _ => {}
            });
        let tone = AppSettings::try_get(cx).map_or(0, |settings| settings.emoji_skin_tone);
        let server_changed = server
            .as_ref()
            .map(|server| cx.observe(&server.emotes, |this, _, cx| this.rebuild(cx)));
        let mut this = Self {
            beside,
            dismissed_on_trigger: false,
            focus,
            search,
            scroll: UniformListScrollHandle::new(),
            sections: Vec::new(),
            rail: Vec::new(),
            layout: Layout {
                rows: Vec::new(),
                starts: Vec::new(),
            },
            hovered: None,
            tone,
            on_pick,
            server,
            media,
            _server_changed: server_changed,
            entrance: Entrance::new(motion::STANDARD),
            _search_changed: search_changed,
        };
        this.rebuild(cx);
        this
    }

    pub(super) fn dismissed_on_trigger(&self) -> bool {
        self.dismissed_on_trigger
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_owned()
    }

    fn searching(&self, cx: &App) -> bool {
        !self.query(cx).is_empty()
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let tone = catalog::tone(self.tone);
        let query = self.query(cx);
        let custom: Vec<ReactionEmoji> = self
            .server
            .iter()
            .flat_map(|server| &server.emotes.read(cx).emojis)
            .map(|emoji| emoji.reaction())
            .collect();
        self.sections = if query.is_empty() {
            let community = self.server.as_ref().map(|server| catalog::Community {
                name: server.name.clone(),
                emojis: custom,
            });
            catalog::sections(&recents::recent(cx), community, tone)
        } else {
            vec![search::search(&query, &custom, &recents::recent(cx), tone)]
        };
        self.layout = catalog::layout(&self.sections);
        if query.is_empty() {
            self.rail = self
                .sections
                .iter()
                .map(|section| (section.title.clone(), section.mark))
                .collect();
        }
        cx.notify();
    }

    fn first_found(&self, cx: &App) -> Option<Tile> {
        if !self.searching(cx) {
            return None;
        }
        self.sections.first()?.tiles.first().cloned()
    }

    fn pick(&self, tile: &Tile, window: &mut Window, cx: &mut Context<Self>) {
        (self.on_pick)(tile.reaction(), window, cx);
        cx.emit(OverlayCloseRequested);
    }

    fn cycle_tone(&mut self, cx: &mut Context<Self>) {
        self.tone = (self.tone + 1) % catalog::TONES.len() as u8;
        let tone = self.tone;
        if AppSettings::try_get(cx).is_some() {
            AppSettings::update(cx, |settings| settings.emoji_skin_tone = tone);
        }
        self.rebuild(cx);
    }

    /// The section whose rows are at the top of the grid.
    fn current_section(&self) -> usize {
        let offset = self.scroll.0.borrow().base_handle.offset().y;
        let top = (-offset / TILE).max(0.) as usize;
        self.layout
            .starts
            .iter()
            .rposition(|start| *start <= top)
            .unwrap_or(0)
    }

    fn render_search(&self, cx: &Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let tone_sample = emojis::get(TONE_SAMPLE)
            .map(|hand| match catalog::tone(self.tone) {
                emojis::SkinTone::Default => hand,
                tone => hand.with_skin_tone(tone).unwrap_or(hand),
            })
            .map_or(TONE_SAMPLE, emojis::Emoji::as_str);
        h_flex()
            .p(GAP)
            .gap(GAP)
            .items_center()
            .border_b_1()
            .border_color(t.hairline)
            .child(
                h_flex()
                    .flex_1()
                    .h(px(32.))
                    .px(px(8.))
                    .gap(px(6.))
                    .items_center()
                    .rounded(t.radius(Radius::Control))
                    .bg(t.well)
                    .shadow(vec![t.edge()])
                    .child(
                        Icon::new(IconName::Search)
                            .size(px(14.))
                            .flex_none()
                            .text_color(t.ink_muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.search).appearance(false)),
                    ),
            )
            .child(
                div()
                    .id("emoji-skin-tone")
                    .size(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(t.radius(Radius::Control))
                    .cursor_pointer()
                    .hover(|el| el.bg(t.hover))
                    .tip("Skin tone")
                    .on_click(cx.listener(|this, _, _, cx| this.cycle_tone(cx)))
                    .child(EmojiGlyph::new(tone_sample, px(20.))),
            )
    }

    fn render_rail(&self, cx: &Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let current = (!self.searching(cx)).then(|| self.current_section());
        v_flex()
            .w(RAIL)
            .flex_none()
            .py(GAP)
            .gap(px(2.))
            .items_center()
            .border_r_1()
            .border_color(t.hairline)
            .children(self.rail.iter().enumerate().map(|(index, (title, mark))| {
                let active = current == Some(index);
                div()
                    .id(("emoji-section", index))
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(t.radius(Radius::Control))
                    .cursor_pointer()
                    .when(active, |el| el.bg(t.accent_wash))
                    .when(!active, |el| el.hover(|el| el.bg(t.hover)))
                    .tip(title.clone())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.searching(cx) {
                            this.search
                                .update(cx, |search, cx| search.set_value("", window, cx));
                            this.rebuild(cx);
                        }
                        if let Some(start) = this.layout.starts.get(index) {
                            this.scroll.scroll_to_item(*start, ScrollStrategy::Top);
                            cx.notify();
                        }
                    }))
                    .child(match mark {
                        Mark::Icon(icon) => Icon::new(*icon)
                            .size(px(16.))
                            .text_color(if active { t.accent_text } else { t.ink_faint })
                            .into_any_element(),
                        Mark::Community => self.community_avatar(px(20.)),
                    })
            }))
    }

    fn render_row(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let t = Tokens::get(cx);
        match &self.layout.rows[index] {
            Row::Header(section) => div()
                .h(TILE)
                .px(px(4.))
                .pb(px(4.))
                .flex()
                .items_end()
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.ink_faint)
                .child(self.sections[*section].title.clone())
                .into_any_element(),
            Row::Tiles(tiles) => h_flex()
                .h(TILE)
                .children(tiles.iter().enumerate().map(|(column, tile)| {
                    let hovered = self.hovered.as_ref().is_some_and(|it| it.same(tile));
                    let (hover, pick) = (tile.clone(), tile.clone());
                    div()
                        .id(("emoji-tile", index * COLUMNS + column))
                        .size(TILE)
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(t.radius(Radius::Control))
                        .cursor_pointer()
                        .when(hovered, |el| el.bg(t.hover))
                        .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                            if *over {
                                this.hovered = Some(hover.clone());
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.pick(&pick, window, cx);
                        }))
                        .child(
                            self.glyph(tile, GLYPH)
                                .scale(if hovered { 1.15 } else { 1. }),
                        )
                }))
                .into_any_element(),
        }
    }

    fn render_grid(&self, cx: &Context<Self>) -> AnyElement {
        let t = Tokens::get(cx);
        if self.layout.rows.len() <= 1 {
            return v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .text_color(t.ink_faint)
                .child(Icon::new(IconName::FaceSlightlySmiling).size(px(28.)))
                .child(div().text_size(px(13.)).child("No emoji match"))
                .into_any_element();
        }
        let view = cx.entity();
        let rows = uniform_list("emoji-grid", self.layout.rows.len(), move |range, _, cx| {
            view.update(cx, |this, cx| {
                range.map(|index| this.render_row(index, cx)).collect()
            })
        })
        .track_scroll(&self.scroll)
        .size_full()
        .px(GRID_PADDING)
        .pb(GRID_PADDING);
        div()
            .id("emoji-grid-frame")
            .flex_1()
            .min_w_0()
            .h_full()
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .child(SmoothScroll::new("emoji-grid-smooth", &self.scroll, rows))
            .into_any_element()
    }

    /// A tile's emoji: drawn from the font or CDN, or the community's picture.
    fn glyph(&self, tile: &Tile, size: Pixels) -> EmojiGlyph {
        match tile {
            Tile::Custom(emoji) => {
                EmojiGlyph::new(emoji.name.clone(), size).picture(self.media.emoji(emoji))
            }
            unicode => EmojiGlyph::new(unicode.text().unwrap_or_default(), size),
        }
    }

    fn community_avatar(&self, size: Pixels) -> AnyElement {
        let Some(server) = &self.server else {
            return div().into_any_element();
        };
        let icon = server.icon.clone().map(|still| AvatarSource {
            still,
            animated: None,
        });
        UserAvatar::new(server.name.clone(), icon)
            .size(size)
            .into_any_element()
    }

    fn render_footer(&self, cx: &Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        h_flex()
            .h(px(48.))
            .px(px(12.))
            .gap(px(10.))
            .items_center()
            .border_t_1()
            .border_color(t.hairline)
            .bg(t.well)
            .map(|el| match &self.hovered {
                Some(tile @ Tile::Custom(emoji)) => el.child(self.glyph(tile, px(28.))).child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.ink)
                        .truncate()
                        .child(format!(":{}:", emoji.name)),
                ),
                Some(tile) => {
                    let names = tile.names();
                    el.child(self.glyph(tile, px(28.))).child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.ink)
                                    .truncate()
                                    .child(sentence_case(&tile.description())),
                            )
                            .when_some(names.first(), |el, code| {
                                el.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(t.ink_muted)
                                        .truncate()
                                        .child(format!(":{code}:")),
                                )
                            }),
                    )
                }
                None => el.child(
                    div()
                        .text_size(px(13.))
                        .text_color(t.ink_faint)
                        .child("Pick an emoji"),
                ),
            })
    }
}

impl Render for EmojiPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.entrance.progress(window, cx);
        let t = Tokens::get(cx);
        let width = RAIL + TILE * COLUMNS as f32 + GRID_PADDING * 2.;
        let card = raised(cx)
            .id("emoji-picker")
            .relative()
            .top(px((1. - p) * 8.))
            .opacity(p)
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(close_on_escape(cx))
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.dismissed_on_trigger = this.beside.contains(&event.position);
                cx.emit(OverlayCloseRequested);
            }))
            .occlude()
            .overflow_hidden()
            .w(width)
            .text_color(t.ink)
            .child(self.render_search(cx))
            .child(
                h_flex()
                    .h(GRID_HEIGHT)
                    .child(self.render_rail(cx))
                    .child(self.render_grid(cx)),
            )
            .child(self.render_footer(cx));
        Positioner::side(self.beside)
            .placement(Placement::Left)
            .align(Align::Start)
            .offset(GAP)
            .margin(GAP)
            .child(card)
    }
}

fn sentence_case(name: &str) -> String {
    let mut chars = name.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}
