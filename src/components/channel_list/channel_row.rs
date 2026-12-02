use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::ChannelKind;
use crate::components::ClickHandler;

/// One channel in the list: its kind's icon and its name.
#[derive(IntoElement)]
pub struct ChannelRow {
    id: ElementId,
    kind: ChannelKind,
    name: SharedString,
    selected: bool,
    on_click: Option<ClickHandler>,
}

impl ChannelRow {
    pub fn new(id: impl Into<ElementId>, kind: ChannelKind, name: SharedString) -> Self {
        Self {
            id: id.into(),
            kind,
            name,
            selected: false,
            on_click: None,
        }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

fn channel_icon(kind: ChannelKind) -> IconName {
    match kind {
        ChannelKind::Voice => IconName::Volume2,
        ChannelKind::Announcement => IconName::Megaphone,
        ChannelKind::Forum => IconName::MessagesSquare,
        ChannelKind::Media => IconName::Image,
        ChannelKind::Link => IconName::Link,
        ChannelKind::Category => IconName::Folder,
        ChannelKind::Text | ChannelKind::Other(_) => IconName::Hash,
    }
}

impl RenderOnce for ChannelRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (accent, foreground) = (theme.sidebar_accent, theme.foreground);
        div()
            .id(self.id)
            .mx_2()
            .px_2()
            .h_8()
            .flex()
            .items_center()
            .gap_1p5()
            .rounded_md()
            .text_color(theme.muted_foreground)
            .map(|row| {
                if self.selected {
                    row.bg(accent).text_color(foreground)
                } else {
                    row.hover(|row| row.bg(accent.opacity(0.5)).text_color(foreground))
                }
            })
            .child(Icon::new(channel_icon(self.kind)).small())
            .child(div().flex_1().min_w_0().truncate().child(self.name))
            .when_some(self.on_click, |row, handler| {
                row.cursor_pointer().on_click(handler)
            })
    }
}
