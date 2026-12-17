mod account;
mod appearance;
mod layout;
mod links;
mod slider_field;
mod voice;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    FocusTrapElement as _, Icon, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::chat::Author;
use crate::components::modal_overlay::{self, OverlayCloseRequested};
use crate::components::sign_out_button::SignOutButton;
use crate::components::smooth_scroll::SmoothScroll;
use crate::components::user_avatar::UserAvatar;
use crate::design::surface::{Tip as _, capsule, icon_button};
use crate::design::tokens::Tokens;
use crate::settings::AppSettings;

/// Keeps controls lined up across Voice & Audio and Links.
const FIELD_WIDTH: Pixels = px(260.);
const SIDEBAR_WIDTH: Pixels = px(248.);
const CONTENT_MAX_WIDTH: Pixels = px(740.);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Account,
    Appearance,
    Voice,
    Links,
}

impl Page {
    const ALL: [Self; 4] = [Self::Account, Self::Appearance, Self::Voice, Self::Links];

    fn title(self) -> &'static str {
        match self {
            Self::Account => "Account",
            Self::Appearance => "Appearance",
            Self::Voice => "Voice & Audio",
            Self::Links => "Links",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::Account => "Your profile and session on this device.",
            Self::Appearance => "How Lemon looks on this computer.",
            Self::Voice => "Choose your microphone, speakers, and call levels.",
            Self::Links => "Send social links through embed-friendly hosts.",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Account => IconName::User,
            Self::Appearance => IconName::Palette,
            Self::Voice => IconName::Mic,
            Self::Links => IconName::Link,
        }
    }
}

pub(super) struct SettingsOverlay {
    focus: FocusHandle,
    user: Author,
    sign_out: Entity<SignOutButton>,
    page: Page,
    search: Entity<InputState>,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<OverlayCloseRequested> for SettingsOverlay {}

impl SettingsOverlay {
    pub(super) fn new(
        focus: FocusHandle,
        user: Author,
        sign_out: Entity<SignOutButton>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let subscriptions = [
            cx.observe_global::<AppSettings>(|_, cx| cx.notify()),
            cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        Self {
            focus,
            user,
            sign_out,
            page: Page::Appearance,
            search,
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    fn select(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != page {
            self.page = page;
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        if !self.search.read(cx).value().is_empty() {
            self.search
                .update(cx, |search, cx| search.set_value("", window, cx));
        }
        cx.notify();
    }

    fn page_sections(
        &self,
        page: Page,
        query: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        match page {
            Page::Account => account::sections(&self.user, &self.sign_out, query, cx),
            Page::Appearance => appearance::sections(query, cx),
            Page::Voice => voice::sections(query, window, cx),
            Page::Links => links::sections(query, window, cx),
        }
    }

    fn render_sidebar(&self, query: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (hover, ink, muted, faint) = (t.hover, t.ink, t.ink_muted, t.ink_faint);
        let sidebar_bg = if t.is_dark() {
            t.well
        } else {
            t.ink.opacity(0.03)
        };

        let ctrl_r = t.control_radius();
        let back = h_flex()
            .id("settings-back")
            .h(px(32.))
            .px(px(10.))
            .gap(px(8.))
            .rounded(ctrl_r)
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(muted)
            .cursor_pointer()
            .hover(move |s| s.bg(hover).text_color(ink))
            .on_click(modal_overlay::dismiss_listener(cx))
            .child(Icon::new(IconName::ArrowLeft).size(px(14.)))
            .child("Back to chats");

        let search_box = h_flex()
            .h(px(32.))
            .px(px(10.))
            .gap(px(6.))
            .rounded(ctrl_r)
            .bg(if t.is_dark() {
                t.ink.opacity(0.04)
            } else {
                t.raised
            })
            .shadow(vec![t.edge()])
            .child(
                Icon::new(IconName::Search)
                    .size(px(13.))
                    .text_color(faint)
                    .flex_none(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.search).appearance(false).small()),
            );

        let nav_heading = |label: &'static str| {
            div()
                .px(px(10.))
                .pt(px(14.))
                .pb(px(4.))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(faint)
                .child(label)
        };

        let nav_item = |page: Page, cx: &mut Context<Self>| {
            let active = query.is_empty() && self.page == page;
            h_flex()
                .id(("settings-nav", page as usize))
                .h(px(34.))
                .px(px(10.))
                .gap(px(10.))
                .rounded(ctrl_r)
                .text_size(px(13.5))
                .cursor_pointer()
                .map(|row| {
                    if active {
                        capsule(row, cx)
                            .text_color(ink)
                            .font_weight(FontWeight::MEDIUM)
                    } else {
                        row.text_color(muted)
                            .hover(move |s| s.bg(hover).text_color(ink))
                    }
                })
                .on_click(cx.listener(move |this, _, window, cx| this.select(page, window, cx)))
                .child(
                    Icon::new(page.icon())
                        .size(px(15.))
                        .flex_none()
                        .text_color(if active { ink } else { faint }),
                )
                .child(page.title())
        };

        let footer = h_flex()
            .px(px(10.))
            .py(px(10.))
            .gap(px(10.))
            .items_center()
            .border_t_1()
            .border_color(t.hairline)
            .child(UserAvatar::new(self.user.name.clone(), self.user.avatar.clone()).size(px(26.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(muted)
                    .child(self.user.name.clone()),
            )
            .child(
                div()
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(t.radius(5.))
                    .bg(t.hover)
                    .text_size(px(10.5))
                    .text_color(faint)
                    .child("Esc"),
            );

        v_flex()
            .w(SIDEBAR_WIDTH)
            .h_full()
            .flex_none()
            .bg(sidebar_bg)
            .border_r_1()
            .border_color(t.hairline)
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p(px(12.))
                    .gap(px(8.))
                    .child(back)
                    .child(search_box)
                    .child(
                        v_flex()
                            .gap(px(2.))
                            .child(nav_heading("Your Account"))
                            .child(nav_item(Page::Account, cx))
                            .child(nav_heading("App Settings"))
                            .child(nav_item(Page::Appearance, cx))
                            .child(nav_item(Page::Voice, cx))
                            .child(nav_item(Page::Links, cx)),
                    ),
            )
            .child(footer)
    }

    fn render_content(
        &self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = Tokens::get(cx);
        let (ink, muted) = (t.ink, t.ink_muted);

        let body: Vec<AnyElement> = if query.is_empty() {
            let header = v_flex()
                .gap(px(4.))
                .mb(px(8.))
                .child(
                    div()
                        .text_size(px(22.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink)
                        .child(self.page.title()),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(muted)
                        .child(self.page.subtitle()),
                )
                .into_any_element();
            let mut items = vec![header];
            items.extend(self.page_sections(self.page, "", window, cx));
            items
        } else {
            let mut items = vec![
                v_flex()
                    .gap(px(4.))
                    .mb(px(8.))
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink)
                            .child("Search results"),
                    )
                    .child(div().text_size(px(13.)).text_color(muted).child(format!(
                        "Matching “{}”",
                        self.search.read(cx).value().trim()
                    )))
                    .into_any_element(),
            ];
            let mut found = false;
            for page in Page::ALL {
                let matched = self.page_sections(page, query, window, cx);
                if !matched.is_empty() {
                    found = true;
                    items.push(
                        div()
                            .pt(px(6.))
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink)
                            .child(page.title())
                            .into_any_element(),
                    );
                    items.extend(matched);
                }
            }
            if !found {
                items.push(
                    div()
                        .py(px(24.))
                        .text_size(px(13.5))
                        .text_color(muted)
                        .child("No settings match your search.")
                        .into_any_element(),
                );
            }
            items
        };

        let close = icon_button("close-settings", IconName::Close, cx)
            .tip("Close (Esc)")
            .on_click(modal_overlay::dismiss_listener(cx));

        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(SmoothScroll::new(
                "settings-body-smooth",
                &self.scroll,
                div()
                    .id("settings-body")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(CONTENT_MAX_WIDTH)
                            .mx_auto()
                            .px(px(36.))
                            .pt(px(32.))
                            .pb(px(40.))
                            .gap(px(18.))
                            .children(body),
                    ),
            ))
            .child(div().absolute().top(px(14.)).right(px(14.)).child(close))
    }
}

impl Render for SettingsOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let viewport = window.viewport_size();
        let width = (viewport.width - px(80.)).min(px(1360.)).max(px(640.));
        let height = (viewport.height - px(108.)).max(px(440.));
        let query = self.search.read(cx).value().trim().to_ascii_lowercase();
        let scrim = black().opacity(if t.is_dark() { 0.52 } else { 0.28 });

        let backdrop = div()
            .id("settings-backdrop")
            .absolute()
            .inset_0()
            .bg(scrim)
            .occlude()
            .on_click(modal_overlay::dismiss_listener(cx));

        let pane = h_flex()
            .id("settings-pane")
            .flex_none()
            .w(width)
            .h(height)
            .rounded(t.sheet_radius())
            .overflow_hidden()
            .bg(t.raised)
            .text_color(t.ink)
            .shadow(t.float_shadow())
            .occlude()
            .child(self.render_sidebar(&query, cx))
            .child(self.render_content(&query, window, cx))
            .focus_trap("settings-overlay", &self.focus);

        let frame = div().id("settings-overlay").track_focus(&self.focus);
        modal_overlay::render(frame, backdrop, pane, cx)
    }
}
