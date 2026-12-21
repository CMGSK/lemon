use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use crate::control::Tone;
use lemon_theme::tokens::{Radius, TextSize, Tokens};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Look {
    #[default]
    Soft,
    Solid,
    Key,
    OverMedia,
}

#[derive(IntoElement)]
pub struct Badge {
    label: SharedString,
    tone: Option<Tone>,
    look: Look,
}

impl Badge {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            tone: None,
            look: Look::default(),
        }
    }

    pub fn key(label: impl Into<SharedString>) -> Self {
        Self {
            look: Look::Key,
            ..Self::new(label)
        }
    }

    pub fn over_media(label: impl Into<SharedString>) -> Self {
        Self {
            look: Look::OverMedia,
            ..Self::new(label)
        }
    }

    pub fn live() -> Self {
        Self::new("LIVE").tone(Tone::Danger).solid()
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
    }

    pub fn solid(mut self) -> Self {
        self.look = Look::Solid;
        self
    }
}

impl RenderOnce for Badge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let color = self.tone.map(|tone| tone.color(t));
        let (fill, text) = match (self.look, color) {
            (Look::OverMedia, _) => (black().opacity(0.6), white()),
            (Look::Solid, color) => (color.unwrap_or(t.ink), white()),
            (_, Some(color)) => (color.opacity(0.16), color),
            (_, None) => (t.hover, t.ink_muted),
        };
        let badge = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(18.))
            .px(px(6.))
            .rounded(t.radius(Radius::Chip))
            .bg(fill)
            .text_size(TextSize::Micro)
            .line_height(px(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text)
            .whitespace_nowrap()
            .child(self.label);
        match self.look {
            Look::Key => badge
                .font_family(cx.theme().mono_font_family.clone())
                .shadow(vec![t.edge()]),
            _ => badge,
        }
    }
}
