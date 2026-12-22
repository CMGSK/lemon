use gpui_kit::*;

use crate::call::VoiceCall;
use lemon_video::CaptureTarget;

pub(crate) struct ShareDoor(WeakEntity<VoiceCall>);

impl Global for ShareDoor {}

impl ShareDoor {
    pub(crate) fn open(call: &Entity<VoiceCall>, cx: &mut App) {
        if lemon_video::can_list_sources() {
            Self::show_picker(call, cx);
        } else {
            call.update(cx, |call, cx| call.share(CaptureTarget::Ask, cx));
        }
    }

    pub(crate) fn show_picker(call: &Entity<VoiceCall>, cx: &mut App) {
        cx.set_global(Self(call.downgrade()));
    }

    pub(crate) fn call(cx: &App) -> Option<Entity<VoiceCall>> {
        cx.try_global::<Self>()?.0.upgrade()
    }
}
