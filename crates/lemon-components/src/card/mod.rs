use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::button::IconButton;
use lemon_theme::tokens::{Radius, TextSize, Tokens};

const INSET: Pixels = px(18.);

pub fn section_label(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(TextSize::Caption)
        .font_weight(FontWeight::MEDIUM)
        .text_color(Tokens::get(cx).ink_faint)
        .child(text.into())
}

#[derive(Default, IntoElement)]
pub struct Card {
    title: Option<SharedString>,
    rows: Vec<AnyElement>,
}

impl Card {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn row(mut self, row: impl IntoElement) -> Self {
        self.rows.push(row.into_any_element());
        self
    }

    pub fn rows(mut self, rows: impl IntoIterator<Item = AnyElement>) -> Self {
        self.rows.extend(rows);
        self
    }
}

impl RenderOnce for Card {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let hairline = t.hairline;
        let rows = self.rows.into_iter().enumerate().flat_map(|(index, row)| {
            let line = (index > 0).then(|| {
                div()
                    .flex_none()
                    .h(px(1.))
                    .mx(INSET)
                    .bg(hairline)
                    .into_any_element()
            });
            line.into_iter().chain([row])
        });
        v_flex()
            .w_full()
            .gap(px(8.))
            .children(self.title.map(|title| section_label(title, cx).px(px(4.))))
            .child(
                v_flex()
                    .w_full()
                    .rounded(t.radius(Radius::Card))
                    .bg(t.ink.opacity(0.03))
                    .shadow(vec![t.edge()])
                    .children(rows),
            )
    }
}

pub fn card_row() -> Div {
    v_flex().w_full().px(INSET).py(px(14.)).gap(px(8.))
}

#[derive(IntoElement)]
pub struct SettingRow {
    label: SharedString,
    description: Option<SharedString>,
    control: AnyElement,
    reset: Option<IconButton>,
    stacked: bool,
}

impl SettingRow {
    pub fn new(label: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self {
            label: label.into(),
            description: None,
            control: control.into_any_element(),
            reset: None,
            stacked: false,
        }
    }

    pub fn reset(
        mut self,
        id: impl Into<ElementId>,
        changed: bool,
        on_reset: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.reset = changed.then(|| {
            IconButton::new(id, IconName::RotateCcw, "Reset to default")
                .small()
                .on_click(move |_, window, cx| on_reset(window, cx))
        });
        self
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }
}

impl RenderOnce for SettingRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let text = v_flex()
            .min_w_0()
            .gap(px(2.))
            .child(
                div()
                    .text_size(TextSize::Label)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.ink)
                    .child(self.label),
            )
            .children(self.description.map(|description| {
                div()
                    .text_size(TextSize::Body)
                    .line_height(px(18.))
                    .text_color(t.ink_muted)
                    .child(description)
            }));
        if self.stacked {
            return card_row().child(text).child(self.control);
        }
        h_flex()
            .w_full()
            .min_h(px(56.))
            .px(INSET)
            .py(px(12.))
            .gap(px(20.))
            .items_center()
            .justify_between()
            .child(text.flex_1())
            .child(
                h_flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .children(self.reset)
                    .child(self.control),
            )
    }
}
