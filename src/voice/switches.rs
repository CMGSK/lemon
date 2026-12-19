//! Your mic and headphone switches. They outlive any one call, so you can
//! mute before joining and stay muted across calls.

use gpui_kit::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct VoiceSwitches {
    /// Kept apart from deafened, so undeafening restores it.
    muted: bool,
    deafened: bool,
}

impl Global for VoiceSwitches {}

impl VoiceSwitches {
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    /// Deafened also mutes.
    pub fn muted(self) -> bool {
        self.muted || self.deafened
    }

    pub fn deafened(self) -> bool {
        self.deafened
    }

    /// Unmuting also undeafens.
    pub fn toggle_mute(cx: &mut App) {
        let now = Self::get(cx);
        cx.set_global(Self {
            muted: !now.muted(),
            deafened: false,
        });
    }

    pub fn toggle_deafen(cx: &mut App) {
        let now = Self::get(cx);
        cx.set_global(Self {
            deafened: !now.deafened,
            ..now
        });
    }
}

#[cfg(test)]
mod tests {
    use super::VoiceSwitches;

    #[gpui_kit::test]
    fn deafening_mutes_and_undeafening_restores_the_mic(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            VoiceSwitches::toggle_deafen(cx);
            assert!(VoiceSwitches::get(cx).muted());
            VoiceSwitches::toggle_deafen(cx);
            assert!(!VoiceSwitches::get(cx).muted());

            VoiceSwitches::toggle_mute(cx);
            VoiceSwitches::toggle_deafen(cx);
            VoiceSwitches::toggle_deafen(cx);
            assert!(VoiceSwitches::get(cx).muted(), "muted before deafening");

            VoiceSwitches::toggle_deafen(cx);
            VoiceSwitches::toggle_mute(cx);
            let now = VoiceSwitches::get(cx);
            assert!(!now.muted() && !now.deafened(), "unmuting undeafens");
        });
    }
}
