use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
};
use gpui_kit::*;

use crate::voice::{Encoder, FrameRate, Resolution, ShareSettings, VoiceCall};

pub fn button(call: &Entity<VoiceCall>) -> impl IntoElement {
    let call = call.clone();
    Button::new("share-settings")
        .ghost()
        .small()
        .icon(IconName::ChevronUp)
        .tooltip("Stream settings")
        .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, window, cx| {
            let ceiling = call.read(cx).share_settings().limits.bitrate;
            menu.label(format!(
                "Server limit · {} Mbps",
                ceiling as f64 / 1_000_000.0
            ))
            .submenu(
                "Resolution",
                window,
                cx,
                choices(&call, &Resolution::ALL, resolution, |s| &mut s.resolution),
            )
            .submenu(
                "Frame rate",
                window,
                cx,
                choices(&call, &FrameRate::ALL, frame_rate, |s| &mut s.frame_rate),
            )
            .submenu(
                "Encoder",
                window,
                cx,
                choices(&call, &Encoder::ALL, encoder, |s| &mut s.encoder),
            )
        })
}

fn choices<T: Copy + PartialEq + 'static>(
    call: &Entity<VoiceCall>,
    values: &'static [T],
    label: fn(T) -> &'static str,
    field: fn(&mut ShareSettings) -> &mut T,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    let call = call.clone();
    move |menu, _, cx| {
        let mut settings = call.read(cx).share_settings();
        let chosen = *field(&mut settings);
        values.iter().fold(menu, |menu, &value| {
            let mut candidate = settings;
            *field(&mut candidate) = value;
            if !candidate.allowed() {
                return menu;
            }
            let call = call.clone();
            menu.item(
                PopupMenuItem::new(label(value))
                    .checked(value == chosen)
                    .on_click(move |_, _, cx| {
                        call.update(cx, |call, cx| {
                            let mut settings = call.share_settings();
                            *field(&mut settings) = value;
                            call.set_share_settings(settings, cx);
                        });
                    }),
            )
        })
    }
}

fn resolution(resolution: Resolution) -> &'static str {
    match resolution {
        Resolution::P480 => "480p",
        Resolution::P720 => "720p",
        Resolution::P1080 => "1080p",
        Resolution::P1440 => "1440p",
        Resolution::Source => "Source",
    }
}

fn frame_rate(frame_rate: FrameRate) -> &'static str {
    match frame_rate {
        FrameRate::Fps15 => "15 FPS",
        FrameRate::Fps30 => "30 FPS",
        FrameRate::Fps60 => "60 FPS",
        FrameRate::Fps120 => "120 FPS",
    }
}

fn encoder(encoder: Encoder) -> &'static str {
    match encoder {
        Encoder::H264Gpu => "H264 (GPU)",
        Encoder::H264Cpu => "H264 (CPU)",
        Encoder::Vp9 => "VP9",
        Encoder::Av1 => "AV1",
    }
}
