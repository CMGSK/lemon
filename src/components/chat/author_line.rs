use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::*;

use super::timeline::Author;
use crate::components::context_menu::UserMenu;
use crate::components::emoji_text::EmojiText;
use crate::components::profile_trigger::{ProfileHandler, opens_profile};

/// `--message-line-height`, 1.375rem.
const LINE_HEIGHT: Rems = Rems(1.375);
const NAME_SIZE: Rems = Rems(1.);
/// `--message-timestamp-font-size`.
const TIME_SIZE: Rems = Rems(0.75);

/// A message group's author and time, sharing a baseline as Fluxer's
/// `align-items: baseline` puts them.
#[derive(IntoElement)]
pub struct AuthorLine {
    author: Author,
    time: SharedString,
    on_profile: Option<ProfileHandler>,
    user_menu: UserMenu,
}

impl AuthorLine {
    pub fn new(author: Author, time: SharedString, user_menu: UserMenu) -> Self {
        Self {
            author,
            time,
            on_profile: None,
            user_menu,
        }
    }

    /// Makes clicking the name request the author's profile.
    pub fn on_profile(mut self, handler: Option<ProfileHandler>) -> Self {
        self.on_profile = handler;
        self
    }
}

impl RenderOnce for AuthorLine {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // gpui gives flex no text baselines, so `items_baseline` would line up
        // the boxes' bottoms; the time moves down to the name's baseline.
        let rem = window.rem_size();
        let line_height = LINE_HEIGHT.to_pixels(rem);
        let shift = baseline(
            FontWeight::MEDIUM,
            NAME_SIZE.to_pixels(rem),
            line_height,
            window,
        ) - baseline(
            FontWeight::NORMAL,
            TIME_SIZE.to_pixels(rem),
            line_height,
            window,
        );
        let name = div()
            .id("author-name")
            .text_size(NAME_SIZE)
            .font_weight(FontWeight::MEDIUM)
            .child(EmojiText::new(self.author.name.clone()));
        let name = match self.on_profile {
            Some(on_profile) => self
                .user_menu
                .attach(
                    opens_profile(name, self.author.clone(), on_profile)
                        .hover(|name| name.underline()),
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
                    .text_color(cx.theme().muted_foreground)
                    .child(self.time),
            )
    }
}

/// How far below the top of a `line_height` line the text's baseline sits.
fn baseline(weight: FontWeight, size: Pixels, line_height: Pixels, window: &Window) -> Pixels {
    let font = Font {
        weight,
        ..window.text_style().font()
    };
    let text_system = window.text_system();
    let font = text_system.resolve_font(&font);
    // `descent` is negative: below the baseline.
    let (ascent, descent) = (
        text_system.ascent(font, size),
        -text_system.descent(font, size),
    );
    (line_height - ascent - descent) / 2. + ascent
}
