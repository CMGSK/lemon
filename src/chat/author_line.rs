use std::collections::HashMap;

use gpui_kit::component::h_flex;
use gpui_kit::*;

use super::BODY_TEXT;
use super::timeline::Author;
use crate::context_menu::UserMenu;
use crate::members::profile_trigger::{ProfileHandler, opens_profile};
use lemon_components::text::EmojiText;
use lemon_theme::tokens::{TextSize, Tokens};

const LINE_HEIGHT: Pixels = px(22.);
const NAME_SIZE: Pixels = BODY_TEXT;
const TIME_SIZE: Pixels = TextSize::Caption.px();

#[derive(Default)]
struct BaselineShiftCache {
    shifts: HashMap<SharedString, Pixels>,
}

impl Global for BaselineShiftCache {}

#[derive(IntoElement)]
pub struct AuthorLine {
    author: Author,
    color: Option<u32>,
    time: SharedString,
    on_profile: Option<ProfileHandler>,
}

impl AuthorLine {
    pub fn new(author: Author, time: SharedString) -> Self {
        Self {
            author,
            color: None,
            time,
            on_profile: None,
        }
    }

    pub fn on_profile(mut self, handler: Option<ProfileHandler>) -> Self {
        self.on_profile = handler;
        self
    }

    pub fn color(mut self, color: Option<u32>) -> Self {
        self.color = color;
        self
    }
}

impl RenderOnce for AuthorLine {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (ink, faint) = (t.ink, t.ink_faint);
        let line_height = LINE_HEIGHT;
        let shift = cached_shift(line_height, window, cx);
        let name = div()
            .id("author-name")
            .text_size(NAME_SIZE)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(self.color.map_or(ink, |c| rgb(c).into()))
            .child(EmojiText::new(self.author.name.clone()));
        let name = match self.on_profile {
            Some(on_profile) => UserMenu::attach(
                opens_profile(name, self.author.clone(), on_profile).hover(|name| name.underline()),
                &self.author,
            )
            .into_any_element(),
            None => name.into_any_element(),
        };
        h_flex()
            .items_start()
            .gap_2()
            .line_height(line_height)
            .child(name)
            .child(
                div()
                    .relative()
                    .top(shift)
                    .text_size(TIME_SIZE)
                    .text_color(faint)
                    .child(self.time),
            )
    }
}

fn cached_shift(line_height: Pixels, window: &Window, cx: &mut App) -> Pixels {
    let base = window.text_style().font();
    let family = base.family.clone();
    if let Some(&shift) = cx
        .default_global::<BaselineShiftCache>()
        .shifts
        .get(&family)
    {
        return shift;
    }
    let shift = baseline(&base, FontWeight::SEMIBOLD, NAME_SIZE, line_height, window)
        - baseline(&base, FontWeight::NORMAL, TIME_SIZE, line_height, window);
    let cache = cx.default_global::<BaselineShiftCache>();
    if cache.shifts.len() >= 16 {
        cache.shifts.clear();
    }
    cache.shifts.insert(family, shift);
    shift
}

fn baseline(
    base: &Font,
    weight: FontWeight,
    size: Pixels,
    line_height: Pixels,
    window: &Window,
) -> Pixels {
    let font = Font {
        weight,
        ..base.clone()
    };
    let text_system = window.text_system();
    let font = text_system.resolve_font(&font);
    let (ascent, descent) = (
        text_system.ascent(font, size),
        -text_system.descent(font, size),
    );
    (line_height - ascent - descent) / 2. + ascent
}
