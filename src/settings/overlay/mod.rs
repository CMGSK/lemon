mod advanced;
mod appearance;
mod design_system;
mod door;
pub(crate) mod layout;
mod links;
mod mic_test;
mod profile;
mod profile_preview;
mod screen_share;
#[cfg(test)]
mod tests;
mod theme_card;
mod theme_families;
mod theme_importer;
mod theme_picker;
mod voice;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Icon, h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::auth::sign_out_button::SignOutButton;
use crate::chat::Author;
use crate::prefetch;
use crate::settings::AppSettings;
pub(crate) use door::SettingsDoor;
use lemon_components::avatar::UserAvatar;
use lemon_components::control::clickable;
use lemon_components::feedback::EmptyState;
use lemon_components::field::TextField;
use lemon_components::nav::NavItem;
use lemon_components::overlay::{Appear, Leaving, OverlayCloseRequested};
use lemon_theme::motion;
use lemon_theme::motion::Glide;
use lemon_theme::tokens::{Radius, TextSize, Tokens};
use mic_test::MicTestControl;
use profile_preview::OwnProfile;
pub(crate) use profile_preview::ProfileSource;
use theme_importer::{ThemeImporter, ThemeImporterClosed};
use theme_picker::{OpenThemeImporter, ThemePicker};

const FIELD_WIDTH: Pixels = px(260.);
const SIDEBAR_WIDTH: Pixels = px(248.);
const CONTENT_MAX_WIDTH: Pixels = px(740.);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Page {
    Profile,
    Appearance,
    Voice,
    ScreenShare,
    Links,
    Advanced,
    DesignSystem,
}

impl Page {
    const ALL: [Self; 7] = [
        Self::Profile,
        Self::Appearance,
        Self::Voice,
        Self::ScreenShare,
        Self::Links,
        Self::Advanced,
        Self::DesignSystem,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Profile => "Profile",
            Self::Appearance => "Appearance",
            Self::Voice => "Voice & audio",
            Self::ScreenShare => "Screen share",
            Self::Links => "Links",
            Self::Advanced => "Advanced",
            Self::DesignSystem => "Design system",
        }
    }

    fn subtitle(self) -> Option<&'static str> {
        match self {
            Self::Profile => Some("How you appear to everyone else."),
            Self::ScreenShare => Some("Servers can set lower limits."),
            Self::Links => Some("Swaps links you send for ones that show a preview."),
            _ => None,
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
            Self::DesignSystem => IconName::Component,
        }
    }
}

pub(crate) struct SettingsOverlay {
    focus: FocusHandle,
    user: Author,
    sign_out: Entity<SignOutButton>,
    own: OwnProfile,
    _own_load: Option<Task<()>>,
    page: Page,
    search: Entity<InputState>,
    mic_test: Entity<MicTestControl>,
    scroll: ScrollHandle,
    appear: Appear,
    theme_picker: Entity<ThemePicker>,
    importer: Option<Entity<ThemeImporter>>,
    importer_sub: Option<Subscription>,
    importer_leaving: Leaving,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<OverlayCloseRequested> for SettingsOverlay {}

impl SettingsOverlay {
    pub(crate) fn new(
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
                        || !voice::shows_microphone(&query)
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
            appear: Appear::new(motion::STANDARD, cx),
            theme_picker,
            importer: None,
            importer_sub: None,
            importer_leaving: Leaving::default(),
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
                this.importer_sub = None;
                if let Some(importer) = this.importer.take() {
                    let appear = importer.read(cx).appear().clone();
                    this.importer_leaving.play(
                        importer.into(),
                        &appear,
                        |this| &mut this.importer_leaving,
                        cx,
                    );
                }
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
            Page::Appearance => appearance::sections(query, &self.theme_picker, cx),
            Page::Voice => voice::sections(query, &self.mic_test, window, cx),
            Page::ScreenShare => screen_share::sections(query, window, cx),
            Page::Links => links::sections(query, window, cx),
            Page::Advanced => advanced::sections(query, cx),
            Page::DesignSystem => design_system::sections(query, window, cx),
        }
    }

    fn profile_item(&self, query: &str, glide: &Glide, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::get(cx);
        let (hover, ink, faint) = (t.hover, t.ink, t.ink_faint);
        let active = query.is_empty() && self.page == Page::Profile;
        let select = cx.listener(|this, _, window, cx| this.select(Page::Profile, window, cx));
        let row = h_flex()
            .id("settings-profile")
            .h(px(52.))
            .px(px(8.))
            .gap(px(10.))
            .items_center()
            .rounded(t.radius(Radius::Control))
            .map(|row| {
                if active {
                    row.relative().child(glide.mark())
                } else {
                    row.hover(move |s| s.bg(hover))
                }
            })
            .child(UserAvatar::new(self.user.name.clone(), self.user.avatar.clone()).size(px(36.)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(
                        div()
                            .truncate()
                            .text_size(TextSize::Label)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink)
                            .child(self.user.name.clone()),
                    )
                    .child(
                        h_flex()
                            .gap(px(5.))
                            .items_center()
                            .text_size(TextSize::Caption)
                            .text_color(faint)
                            .child(Icon::new(IconName::Pencil).size(px(11.)))
                            .child("Edit your profile"),
                    ),
            );
        clickable(row, "Edit your profile", cx, select).into_any_element()
    }

    fn render_sidebar(&self, query: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::get(cx);
        let hairline = t.hairline;
        let ctrl_r = t.radius(Radius::Control);
        let back = layout::back_to_chats(cx);

        let glide = Glide::new();
        let nav_item = |page: Page, cx: &mut Context<Self>| {
            let active = query.is_empty() && self.page == page;
            NavItem::new(("settings-nav", page as usize), page.icon(), page.title())
                .active(active.then(|| glide.clone()))
                .on_click(cx.listener(move |this, _, window, cx| this.select(page, window, cx)))
                .into_any_element()
        };

        let items = vec![
            self.profile_item(query, &glide, cx),
            layout::nav_heading("App settings", cx).into_any_element(),
            nav_item(Page::Appearance, cx),
            nav_item(Page::Voice, cx),
            nav_item(Page::ScreenShare, cx),
            nav_item(Page::Links, cx),
            layout::nav_heading("Developer", cx).into_any_element(),
            nav_item(Page::Advanced, cx),
            nav_item(Page::DesignSystem, cx),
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
            .child(TextField::search(&self.search))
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
        let key = if query.is_empty() {
            ElementId::from(("settings-page", self.page as usize))
        } else {
            ElementId::from("settings-search")
        };
        let shown = motion::presence(key, true, motion::STANDARD, window, cx).unwrap_or(1.);
        let ink = Tokens::get(cx).ink;

        let body: Vec<AnyElement> = if query.is_empty() {
            let subtitle = self.page.subtitle().map(SharedString::from);
            let header = layout::page_header(self.page.title(), subtitle, cx);
            let mut items = vec![header.into_any_element()];
            items.extend(self.page_sections(self.page, "", window, cx));
            items
        } else {
            let matching = format!("Matching “{}”", self.search.read(cx).value().trim());
            let header = layout::page_header("Search results", Some(matching.into()), cx);
            let mut items = vec![header.into_any_element()];
            let mut found = false;
            for page in Page::ALL {
                let matched = self.page_sections(page, query, window, cx);
                if !matched.is_empty() {
                    found = true;
                    items.push(
                        div()
                            .pt(px(6.))
                            .text_size(TextSize::Label)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink)
                            .child(page.title())
                            .into_any_element(),
                    );
                    items.extend(matched);
                }
            }
            if !found {
                items.push(EmptyState::new("No settings match your search.").into_any_element());
            }
            items
        };

        layout::page_body("settings-body", &self.scroll, shown, body)
    }
}

impl Render for SettingsOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entrance = self.appear.progress(window, cx);
        let query = self.search.read(cx).value().trim().to_ascii_lowercase();
        let frame = div()
            .id("settings-overlay")
            .track_focus(&self.focus)
            .children(
                self.importer_leaving
                    .view()
                    .map(|importer| deferred(importer).with_priority(2)),
            )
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
