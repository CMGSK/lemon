mod advanced;
mod appearance;
mod door;
pub(in crate::components) mod layout;
mod links;
mod mic_test;
mod open_vsx;
mod profile;
mod profile_preview;
mod screen_share;
mod slider_field;
mod theme_families;
mod theme_importer;
mod theme_picker;
mod voice;

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Icon, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::components::chat::Author;
use crate::components::modal_overlay::{Entrance, OverlayCloseRequested};
use crate::components::sign_out_button::SignOutButton;
use crate::components::user_avatar::UserAvatar;
use crate::prefetch;
use crate::settings::AppSettings;
pub(super) use door::SettingsDoor;
use lemon_theme::glide::Glide;
use lemon_theme::motion;
use lemon_theme::tokens::{Radius, Tokens};
use mic_test::MicTestControl;
use profile_preview::OwnProfile;
pub(super) use profile_preview::ProfileSource;
use theme_importer::{ThemeImporter, ThemeImporterClosed};
use theme_picker::{OpenThemeImporter, ThemePicker};

/// Keeps controls lined up across Voice & Audio and Links.
const FIELD_WIDTH: Pixels = px(260.);
const SIDEBAR_WIDTH: Pixels = px(248.);
const CONTENT_MAX_WIDTH: Pixels = px(740.);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Profile,
    Appearance,
    Voice,
    ScreenShare,
    Links,
    Advanced,
}

impl Page {
    const ALL: [Self; 6] = [
        Self::Profile,
        Self::Appearance,
        Self::Voice,
        Self::ScreenShare,
        Self::Links,
        Self::Advanced,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Profile => "Profile",
            Self::Appearance => "Appearance",
            Self::Voice => "Voice & Audio",
            Self::ScreenShare => "Screen share",
            Self::Links => "Links",
            Self::Advanced => "Advanced",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::Profile => "How you appear to everyone else.",
            Self::Appearance => "How Lemon looks on this computer.",
            Self::Voice => "Choose your microphone, speakers and call levels.",
            Self::ScreenShare => "The quality of the screen you share in calls.",
            Self::Links => "Send social links through embed-friendly hosts.",
            Self::Advanced => "Diagnostics for when something feels off.",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Profile => IconName::CircleUser,
            Self::Appearance => IconName::Palette,
            Self::Voice => IconName::Mic,
            Self::ScreenShare => IconName::ScreenShare,
            Self::Links => IconName::Link,
            Self::Advanced => IconName::Wrench,
        }
    }
}

pub(super) struct SettingsOverlay {
    focus: FocusHandle,
    user: Author,
    sign_out: Entity<SignOutButton>,
    own: OwnProfile,
    _own_load: Option<Task<()>>,
    page: Page,
    search: Entity<InputState>,
    mic_test: Entity<MicTestControl>,
    scroll: ScrollHandle,
    entrance: Entrance,
    theme_picker: Entity<ThemePicker>,
    importer: Option<Entity<ThemeImporter>>,
    importer_sub: Option<Subscription>,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<OverlayCloseRequested> for SettingsOverlay {}

impl SettingsOverlay {
    pub(super) fn new(
        focus: FocusHandle,
        user: Author,
        sign_out: Entity<SignOutButton>,
        profile: Option<ProfileSource>,
        page: Page,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let mic_test = cx.new(MicTestControl::new);
        let theme_picker = cx.new(|cx| ThemePicker::new(window, cx));
        let subscriptions = [
            cx.observe_global::<AppSettings>(|_, cx| cx.notify()),
            cx.subscribe(&search, |this, search, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = search.read(cx).value().trim().to_ascii_lowercase();
                    if (query.is_empty() && this.page != Page::Voice)
                        || !voice::matches_mic_test(&query)
                    {
                        this.mic_test.update(cx, MicTestControl::stop);
                    }
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &theme_picker,
                window,
                |this, _, _: &OpenThemeImporter, window, cx| this.open_theme_importer(window, cx),
            ),
        ];
        let mut this = Self {
            focus,
            user,
            sign_out,
            own: OwnProfile::new(profile.as_ref()),
            _own_load: None,
            page,
            search,
            mic_test,
            scroll: ScrollHandle::new(),
            entrance: Entrance::new(Duration::from_millis(180)),
            theme_picker,
            importer: None,
            importer_sub: None,
            _subscriptions: subscriptions,
        };
        if let Some(ProfileSource {
            pending,
            media,
            guild,
            ..
        }) = profile
        {
            this._own_load = prefetch::deliver(&mut this, pending, cx, move |this, result, cx| {
                this.own.land(result, &media, &guild);
                cx.notify();
            });
        }
        this
    }

    fn open_theme_importer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(importer) = &self.importer {
            importer.update(cx, |importer, cx| importer.focus_search(window, cx));
            return;
        }
        let importer = cx.new(|cx| ThemeImporter::new(window, cx));
        importer.update(cx, |importer, cx| importer.focus_search(window, cx));
        let sub = cx.subscribe_in(
            &importer,
            window,
            |this, _, _: &ThemeImporterClosed, window, cx| {
                this.importer = None;
                this.importer_sub = None;
                window.focus(&this.focus, cx);
                cx.notify();
            },
        );
        self.importer = Some(importer);
        self.importer_sub = Some(sub);
        cx.notify();
    }

    fn select(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if page != Page::Voice {
            self.mic_test.update(cx, MicTestControl::stop);
        }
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
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        match page {
            Page::Profile => profile::sections(&self.user, &self.own, query, cx),
            Page::Appearance => appearance::sections(query, &self.theme_picker, window, cx),
            Page::Voice => voice::sections(query, &self.mic_test, window, cx),
            Page::ScreenShare => screen_share::sections(query, window, cx),
            Page::Links => links::sections(query, window, cx),
            Page::Advanced => advanced::sections(query, cx),
        }
    }

    /// You, at the head of the nav: opens the Profile page.
    fn profile_item(&self, query: &str, glide: &Glide, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::get(cx);
        let (hover, ink, faint) = (t.hover, t.ink, t.ink_faint);
        let active = query.is_empty() && self.page == Page::Profile;
        h_flex()
            .id("settings-profile")
            .h(px(52.))
            .px(px(8.))
            .gap(px(10.))
            .items_center()
            .rounded(t.radius(Radius::Control))
            .cursor_pointer()
            .map(|row| {
                if active {
                    row.relative().child(glide.mark())
                } else {
                    row.hover(move |s| s.bg(hover))
                }
            })
            .on_click(cx.listener(|this, _, window, cx| this.select(Page::Profile, window, cx)))
            .child(UserAvatar::new(self.user.name.clone(), self.user.avatar.clone()).size(px(36.)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink)
                            .child(self.user.name.clone()),
                    )
                    .child(
                        h_flex()
                            .gap(px(5.))
                            .items_center()
                            .text_size(px(12.))
                            .text_color(faint)
                            .child(Icon::new(IconName::Pencil).size(px(11.)))
                            .child("Edit your profile"),
                    ),
            )
            .into_any_element()
    }

    fn render_sidebar(&self, query: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let faint = t.ink_faint;
        let hairline = t.hairline;
        let ctrl_r = t.radius(Radius::Control);
        let back = layout::back_to_chats(cx);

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

        let glide = Glide::new();
        let nav_item = |page: Page, cx: &mut Context<Self>| {
            layout::nav_item(
                ("settings-nav", page as usize),
                page.icon(),
                page.title(),
                query.is_empty() && self.page == page,
                &glide,
                cx,
            )
            .on_click(cx.listener(move |this, _, window, cx| this.select(page, window, cx)))
            .into_any_element()
        };

        let items = vec![
            self.profile_item(query, &glide, cx),
            layout::nav_heading("App Settings", cx).into_any_element(),
            nav_item(Page::Appearance, cx),
            nav_item(Page::Voice, cx),
            nav_item(Page::ScreenShare, cx),
            nav_item(Page::Links, cx),
            nav_item(Page::Advanced, cx),
        ];
        let chosen = query.is_empty().then_some(self.page as usize);
        let nav = glide.track(
            v_flex().gap(px(2.)),
            "settings-nav-glide",
            chosen,
            ctrl_r,
            cx,
            items,
        );

        layout::sidebar()
            .child(back)
            .child(search_box)
            .child(div().flex_1().min_h_0().child(nav))
            .child(div().h(px(1.)).mx(px(10.)).bg(hairline))
            .child(self.sign_out.clone())
    }

    fn render_content(
        &self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // Each page, and the search results, fades in as it replaces the last.
        let key = if query.is_empty() {
            ElementId::from(("settings-page", self.page as usize))
        } else {
            ElementId::from("settings-search")
        };
        let shown = motion::presence(key, true, motion::STANDARD, window, cx).unwrap_or(1.);
        let t = Tokens::get(cx);
        let (ink, muted) = (t.ink, t.ink_muted);

        let body: Vec<AnyElement> = if query.is_empty() {
            let header = layout::page_header(self.page.title(), self.page.subtitle(), cx);
            let mut items = vec![header.into_any_element()];
            items.extend(self.page_sections(self.page, "", window, cx));
            items
        } else {
            let matching = format!("Matching “{}”", self.search.read(cx).value().trim());
            let header = layout::page_header("Search results", matching, cx);
            let mut items = vec![header.into_any_element()];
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

        layout::page_body("settings-body", &self.scroll, shown, body)
    }
}

impl Render for SettingsOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entrance = self.entrance.progress(window, cx);
        let query = self.search.read(cx).value().trim().to_ascii_lowercase();
        let frame = div()
            .id("settings-overlay")
            .track_focus(&self.focus)
            .children(
                self.importer
                    .clone()
                    .map(|importer| deferred(importer).with_priority(2)),
            );
        let sidebar = self.render_sidebar(&query, cx).into_any_element();
        let content = self.render_content(&query, window, cx).into_any_element();
        layout::window_page(
            "settings-overlay",
            frame,
            &self.focus,
            entrance,
            sidebar,
            content,
            cx,
        )
    }
}
