use gpui_kit::*;

use crate::call::VoiceCall;
use lemon_video::CaptureTarget;

pub(crate) struct ShareDoor(Entity<VoiceCall>);

impl Global for ShareDoor {}

impl ShareDoor {
    pub(crate) fn open(call: &Entity<VoiceCall>, cx: &mut App) {
        if lemon_video::can_list_sources() {
            cx.set_global(Self(call.clone()));
        } else {
            call.update(cx, |call, cx| call.share(CaptureTarget::Ask, cx));
        }
    }

    pub(crate) fn call(cx: &App) -> Option<Entity<VoiceCall>> {
        cx.try_global::<Self>().map(|door| door.0.clone())
    }
}
