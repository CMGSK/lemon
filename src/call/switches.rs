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

#[must_use = "release the hold to restore the switches"]
pub struct DeafenHold {
    before: VoiceSwitches,
    during: VoiceSwitches,
}

impl DeafenHold {
    pub fn release(self, cx: &mut App) {
        if VoiceSwitches::get(cx) == self.during {
            cx.set_global(self.before);
        }
    }
}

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

    /// Deafens until the hold is released. A switch flipped in the meantime
    /// wins over the restore.
    pub fn hold_deafened(cx: &mut App) -> DeafenHold {
        let before = Self::get(cx);
        let during = Self {
            deafened: true,
            ..before
        };
        cx.set_global(during);
        DeafenHold { before, during }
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

    #[gpui_kit::test]
    fn a_deafen_hold_restores_the_switches_unless_you_changed_them(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        cx.update(|cx| {
            VoiceSwitches::toggle_mute(cx);
            let hold = VoiceSwitches::hold_deafened(cx);
            assert!(VoiceSwitches::get(cx).deafened());
            hold.release(cx);
            let now = VoiceSwitches::get(cx);
            assert!(now.muted() && !now.deafened(), "back to just muted");

            let hold = VoiceSwitches::hold_deafened(cx);
            VoiceSwitches::toggle_deafen(cx);
            hold.release(cx);
            assert!(!VoiceSwitches::get(cx).deafened(), "your undeafen sticks");

            VoiceSwitches::toggle_deafen(cx);
            let hold = VoiceSwitches::hold_deafened(cx);
            hold.release(cx);
            assert!(
                VoiceSwitches::get(cx).deafened(),
                "already deafened stays deafened"
            );
        });
    }
}
