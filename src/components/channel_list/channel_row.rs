use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::channel_icon::channel_icon;
use crate::components::context_menu::channel_menu;
use crate::components::emoji_text::EmojiText;
use crate::components::{ClickHandler, HoverHandler};
use crate::design::glide::Glide;
use crate::design::motion::{self, HoverFade};
use crate::design::tokens::{Radius, Tokens};
use fluxer_client::ChannelKind;

/// A channel row's height, and the gap above it that keeps rows apart.
pub const ROW_HEIGHT: f32 = 32.;
pub const ROW_GAP: f32 = 2.;
pub(super) const HOME_ROW_HEIGHT: f32 = 38.;
pub(super) const ROW_HOVER_GROUP: &str = "channel-row";

#[derive(IntoElement)]
pub struct ChannelRow {
    id: ElementId,
    kind: ChannelKind,
    name: EmojiText,
    leading: Option<AnyElement>,
    trailing: Option<AnyElement>,
    /// The list's glide, when this is the chosen channel.
    selected: Option<Glide>,
    on_click: Option<ClickHandler>,
    on_hover: Option<HoverHandler>,
}

impl ChannelRow {
    pub fn new(id: impl Into<ElementId>, kind: ChannelKind, name: SharedString) -> Self {
        Self {
            id: id.into(),
            kind,
            name: EmojiText::new(name),
            leading: None,
            trailing: None,
            selected: None,
            on_click: None,
            on_hover: None,
        }
    }

    pub fn selected(mut self, selected: Option<Glide>) -> Self {
        self.selected = selected;
        self
    }

    pub fn leading(mut self, element: impl IntoElement) -> Self {
        self.leading = Some(element.into_any_element());
        self
    }

    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing = Some(element.into_any_element());
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }

    pub fn on_hover(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for ChannelRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let fade = HoverFade::new(self.id.clone(), window, cx);
        let t = Tokens::get(cx);
        let (hover, ink) = (t.hover, t.ink);
        let selected = self.selected.is_some();
        let (height, text_size, line_height) = match self.kind {
            ChannelKind::DirectMessage => (HOME_ROW_HEIGHT, 16., 22.),
            _ => (ROW_HEIGHT, 15., 20.),
        };
        let row = div()
            .id(self.id)
            .when(self.trailing.is_some(), |row| row.group(ROW_HOVER_GROUP))
            .px(px(10.))
            .h(px(height))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(t.radius(Radius::Control))
            .text_color(t.ink_muted)
            .map(|row| match &self.selected {
                Some(glide) => row.relative().text_color(ink).child(glide.mark()),
                None => {
                    row.bg(fade.fill(hover))
                        .text_color(motion::mix(t.ink_muted, ink, fade.amount))
                }
            })
            .child(self.leading.unwrap_or_else(|| {
                channel_icon(self.kind)
                    .size(px(16.))
                    .flex_none()
                    .text_color(if selected { t.ink } else { t.ink_faint })
                    .into_any_element()
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(text_size))
                    .line_height(px(line_height))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .child(self.name),
            )
            .children(self.trailing)
            .when_some(self.on_click, |row, handler| {
                row.cursor_pointer().on_click(handler)
            });
        // Keep tracking hover while the selection capsule covers the fade.
        let row = fade.track(row, self.on_hover);
        // `list()` lays each row out as a root: a flex root shrinks to its
        // content and drops its own margins, so a block wrapper carries the
        // spacing and stretches the row to the sidebar's width.
        div()
            .pt(px(ROW_GAP))
            .px(px(6.))
            .child(channel_menu(row, self.kind))
    }
}
