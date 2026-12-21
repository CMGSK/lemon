//! The server the form signs into, shown the way the guild rail shows a
//! server: its own icon on a glass squircle, its name, and whether it
//! answers.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::probe::{Probe, Signal};
use lemon_theme::tokens::Tokens;
use lemon_theme::{brand, tokens::hue};

/// The guild rail's tile size and corner, so the server looks the same
/// before and after signing in.
const TILE: f32 = 42.;
const TILE_RADIUS: f32 = 13.;

/// The instance as people say it: no scheme, no trailing slash.
pub(super) fn host(instance: &str) -> &str {
    let rest = instance
        .trim()
        .split_once("://")
        .map_or(instance.trim(), |(_, rest)| rest);
    rest.trim_end_matches('/')
}

/// The server's tile, name and status, with `change`, if any, at the end of
/// the row.
pub(super) fn header(host: &str, probe: &Probe, change: Option<impl IntoElement>, cx: &App) -> Div {
    let t = Tokens::get(cx);
    let name = probe.identity().and_then(|identity| identity.name.clone());
    let dot = match probe.signal() {
        Signal::Waiting => t.ink_faint,
        Signal::Up => t.online,
        Signal::Down => t.danger,
    };
    let status = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .min_w_0()
        .font_family(cx.theme().mono_font_family.clone())
        .text_xs()
        .text_color(t.ink_muted)
        .child(div().flex_none().size(px(6.)).rounded_full().bg(dot))
        .when_some(name.as_ref(), |status, _| {
            status.child(div().min_w_0().truncate().child(host.to_owned()))
        })
        .child(
            div()
                .flex_none()
                .text_color(t.ink_faint)
                .child(probe.label()),
        );
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .child(tile(host, probe, cx))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_base()
                        .font_semibold()
                        .child(name.unwrap_or_else(|| host.to_owned())),
                )
                .child(status),
        )
        .children(change)
}

/// The server's icon once it has said what it is; its initials on its own
/// tint when it has none; the lemon until it answers.
fn tile(host: &str, probe: &Probe, cx: &App) -> AnyElement {
    let t = Tokens::get(cx);
    let radius = px(TILE_RADIUS);
    let identity = probe.identity();
    let picture = match identity.and_then(|identity| identity.icon.clone()) {
        Some(url) => img(SharedUri::from(url))
            .size_full()
            .rounded(radius)
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        None if matches!(probe.signal(), Signal::Up) => {
            let (fill, ink) = t.tint(hue::of(host));
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(fill)
                .text_size(px(15.))
                .font_semibold()
                .text_color(ink)
                .child(initial(
                    identity.and_then(|i| i.name.as_deref()).unwrap_or(host),
                ))
                .into_any_element()
        }
        None => return brand::mark(TILE, TILE_RADIUS, IconName::Citrus, cx).into_any_element(),
    };
    div()
        .relative()
        .flex_none()
        .size(px(TILE))
        .rounded(radius)
        .overflow_hidden()
        .child(picture)
        // Over the picture, so the bevel sits on icons too, as on the rail.
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .shadow(vec![t.bevel(), t.edge()]),
        )
        .into_any_element()
}

fn initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(String::new, |c| c.to_uppercase().collect())
}

#[cfg(test)]
mod tests {
    use super::{host, initial};

    #[test]
    fn host_drops_scheme_and_trailing_slash() {
        assert_eq!(host("https://chat.lyly.moe/"), "chat.lyly.moe");
        assert_eq!(host(" http://localhost:8080 "), "localhost:8080");
        assert_eq!(host("fluxer.app"), "fluxer.app");
    }

    #[test]
    fn initial_is_the_first_letter_or_digit() {
        assert_eq!(initial("calvos"), "C");
        assert_eq!(initial("chat.lyly.moe"), "C");
        assert_eq!(initial("_9lives"), "9");
    }
}
