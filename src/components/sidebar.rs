pub struct ServerSidebar;
use gpui_kit::assets::IconName;
use gpui_kit::base::h_flex;
use gpui_kit::component::{Icon, sidebar::*};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

impl Render for ServerSidebar {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let channels = vec![SidebarMenuItem::new("test")];

        Sidebar::new("hola")
            .collapsed(false)
            .collapsible(true)
            .header(
                SidebarHeader::new().child(
                    h_flex()
                        .child(Icon::new(IconName::House))
                        .when(!false, |this| this.child("Home")),
                ),
            )
            .child(
                SidebarGroup::new("Text Channels")
                    .child(SidebarMenu::new().children(channels.into_iter())),
            )
    }
}
