use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, spinner::Spinner, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::control::Tone;
use lemon_theme::tokens::{Radius, TextSize, Tokens};

#[derive(IntoElement)]
pub struct Notice {
    tone: Tone,
    icon: IconName,
    title: Option<SharedString>,
    text: SharedString,
    action: Option<AnyElement>,
}

impl Notice {
    pub fn new(tone: Tone, text: impl Into<SharedString>) -> Self {
        Self {
            tone,
            icon: match tone {
                Tone::Accent => IconName::Info,
                Tone::Online => IconName::CircleCheck,
                Tone::Idle => IconName::TriangleAlert,
                Tone::Danger => IconName::CircleAlert,
            },
            title: None,
            text: text.into(),
            action: None,
        }
    }

    pub fn error(text: impl Into<SharedString>) -> Self {
        Self::new(Tone::Danger, text)
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = icon;
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl RenderOnce for Notice {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let color = self.tone.color(t);
        let titled = self.title.is_some();
        h_flex()
            .w_full()
            .items_start()
            .gap(px(10.))
            .px(px(12.))
            .py(px(10.))
            .rounded(t.radius(Radius::Control))
            .bg(color.opacity(0.12))
            .text_size(TextSize::Body)
            .line_height(px(18.))
            .text_color(t.ink)
            .child(
                div()
                    .flex_none()
                    .pt(px(1.))
                    .text_color(color)
                    .child(Icon::new(self.icon).size(px(16.))),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .children(self.title.map(|title| {
                        div()
                            .text_size(TextSize::Label)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title)
                    }))
                    .child(
                        div()
                            .when(titled, |text| text.text_color(t.ink_muted))
                            .child(self.text),
                    ),
            )
            .children(
                self.action
                    .map(|action| div().flex_none().my(px(-4.)).child(action)),
            )
    }
}

#[derive(IntoElement)]
pub struct Note {
    tone: Option<Tone>,
    icon: Option<IconName>,
    text: SharedString,
    action: Option<AnyElement>,
}

impl Note {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            tone: None,
            icon: None,
            text: text.into(),
            action: None,
        }
    }

    pub fn error(text: impl Into<SharedString>) -> Self {
        Self::new(text).tone(Tone::Danger)
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = Some(tone);
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl RenderOnce for Note {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        h_flex()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .text_size(TextSize::Caption)
            .line_height(px(17.))
            .text_color(self.tone.map_or(t.ink_muted, |tone| tone.color(t)))
            .children(
                self.icon
                    .map(|icon| Icon::new(icon).size(px(13.)).flex_none()),
            )
            .child(div().min_w_0().child(self.text))
            .children(
                self.action
                    .map(|action| div().flex_none().ml(px(4.)).child(action)),
            )
    }
}

#[derive(IntoElement)]
pub struct EmptyState {
    text: SharedString,
}

impl EmptyState {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self { text: text.into() }
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .w_full()
            .px(px(12.))
            .py(px(20.))
            .text_center()
            .text_size(TextSize::Body)
            .text_color(Tokens::get(cx).ink_muted)
            .child(self.text)
    }
}

#[derive(Default, IntoElement)]
pub struct Loading {
    label: Option<SharedString>,
}

impl Loading {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl RenderOnce for Loading {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = Tokens::get(cx).ink_muted;
        h_flex()
            .w_full()
            .py(px(16.))
            .gap(px(8.))
            .items_center()
            .justify_center()
            .text_size(TextSize::Body)
            .text_color(muted)
            .child(Spinner::new().color(muted))
            .children(self.label)
    }
}
