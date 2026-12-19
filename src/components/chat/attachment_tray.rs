//! Draws the composer's attachment tray: each staged file as a tile at the
//! pose the tray physics gave it, and a drop well while files are dragged in.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::tray_physics::{Pose, TILE};
use crate::design::tokens::{Radius, Tokens};

/// The tray's bounds from the last paint, to place a drop in tray space.
pub(super) type TrayBounds = Rc<Cell<Option<Bounds<Pixels>>>>;

pub(super) struct Tile {
    pub pose: Pose,
    pub preview: AnyElement,
    pub failed: bool,
    pub remove: Option<AnyElement>,
}

/// Where files being dragged in would land, and whether to say so.
pub(super) struct Well {
    pub left: f32,
    pub hint: bool,
}

pub(super) fn attachment_tray(
    tiles: Vec<Tile>,
    well: Option<Well>,
    bounds: TrayBounds,
    cx: &App,
) -> Div {
    div()
        .relative()
        .w_full()
        .h(px(TILE))
        .child(
            canvas(move |area, _, _| bounds.set(Some(area)), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        .when_some(well, |tray, well| tray.child(drop_well(well, cx)))
        .children(tiles.into_iter().map(|tile| render_tile(tile, cx)))
}

fn drop_well(well: Well, cx: &App) -> Div {
    let t = Tokens::get(cx);
    div()
        .absolute()
        .left(px(well.left))
        .top_0()
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(TILE))
                .rounded(t.radius(Radius::Control))
                .border_2()
                .border_dashed()
                .border_color(t.accent.opacity(0.7))
                .bg(t.accent.opacity(0.08))
                .text_color(t.accent)
                .child(Icon::new(IconName::Plus).size(px(20.))),
        )
        .when(well.hint, |well| {
            well.child(
                div()
                    .text_sm()
                    .text_color(t.ink_muted)
                    .child("Drop to attach"),
            )
        })
}

fn render_tile(tile: Tile, cx: &App) -> Stateful<Div> {
    let t = Tokens::get(cx);
    let Pose {
        id,
        left,
        bottom,
        width,
        height,
        opacity,
    } = tile.pose;
    let radius = t.radius(Radius::Control);
    div()
        .id(("draft-attachment", id))
        .absolute()
        .left(px(left))
        .top(px(TILE + bottom - height))
        .w(px(width))
        .h(px(height))
        .opacity(opacity)
        .overflow_hidden()
        .rounded(radius)
        .bg(t.well)
        .shadow(t.capsule_shadow())
        .child(tile.preview)
        .when(tile.failed, |tile| {
            tile.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(radius)
                    .border_2()
                    .border_color(t.danger),
            )
        })
        .when_some(tile.remove, |tile, remove| {
            tile.child(div().absolute().top_1().right_1().child(remove))
        })
}
