//! A link that draws its hover from its own hover listener; see
//! [`HoverScope`] for why.

use std::rc::Rc;

use gpui_kit::*;

use super::hover_scope::HoverScope;

/// Builds the link's element, hovered or not.
type Look = Rc<dyn Fn(bool, &App) -> Stateful<Div>>;

#[derive(IntoElement)]
pub struct HoverLink {
    id: ElementId,
    url: SharedString,
    look: Look,
}

impl HoverLink {
    pub fn new(
        id: impl Into<ElementId>,
        url: SharedString,
        look: impl Fn(bool, &App) -> Stateful<Div> + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            url,
            look: Rc::new(look),
        }
    }
}

impl RenderOnce for HoverLink {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (url, look) = (self.url, self.look);
        HoverScope::new(self.id, move |hovered, on_hover, _, cx| {
            let url = url.clone();
            look(hovered, cx)
                .cursor_pointer()
                .on_hover(on_hover)
                .on_click(move |_, _, cx| cx.open_url(&url))
                .into_any_element()
        })
    }
}
