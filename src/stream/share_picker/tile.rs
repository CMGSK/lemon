use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, v_flex};
use gpui_kit::*;

use lemon_components::control::focusable;
use lemon_theme::tokens::{Radius, TextSize, Tokens};
use lemon_video::CaptureSource;

const PAD: f32 = 8.;
const PICTURE_HEIGHT: f32 = 128.;

type OnPick = Box<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(super) struct SourceTile {
    pub index: usize,
    pub source: CaptureSource,
    pub picture: Option<Arc<RenderImage>>,
    pub icon: IconName,
    pub picked: bool,
    pub on_pick: OnPick,
}

impl RenderOnce for SourceTile {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (hover, edge) = (t.hover, if self.picked { t.accent } else { t.hairline });
        let picture = div()
            .flex()
            .items_center()
            .justify_center()
            .w_full()
            .h(px(PICTURE_HEIGHT))
            .rounded(t.radius_within(Radius::Card, PAD))
            .bg(t.well)
            .overflow_hidden()
            .child(match self.picture {
                Some(picture) => img(picture)
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
                None => Icon::new(self.icon)
                    .size(px(24.))
                    .text_color(t.ink_faint)
                    .into_any_element(),
            });
        let on_pick = self.on_pick;
        let tile = v_flex()
            .id(("share-source", self.index))
            .role(Role::RadioButton)
            .aria_label(self.source.name.clone())
            .aria_selected(self.picked)
            .w_full()
            .min_w_0()
            .p(px(PAD))
            .gap(px(6.))
            .rounded(t.radius(Radius::Card))
            .border_1()
            .border_color(edge)
            .cursor_pointer()
            .hover(move |tile| tile.bg(hover))
            .child(picture)
            .child(
                v_flex()
                    .w_full()
                    .px(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(TextSize::Body)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.ink)
                            .child(self.source.name),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(TextSize::Caption)
                            .text_color(t.ink_faint)
                            .child(self.source.detail),
                    ),
            )
            .on_click(move |event, window, cx| on_pick(event.click_count() > 1, window, cx));
        focusable(tile, Vec::new(), t.accent_text)
    }
}
