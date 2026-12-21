//! The mute switch as its own view. While you talk muted it glows and shakes
//! every frame, and only this button redraws for it, not the dock or the call
//! around it.

use gpui_kit::*;

use crate::call::{MutedVoiceLevel, VoiceSwitches};
use lemon_components::muted_voice_cue::muted_voice_cue;
use lemon_theme::surface::Tip as _;

/// Draws the switch in its place's style, lit while `muted`.
pub type SwitchLook = fn(muted: bool, window: &mut Window, cx: &mut App) -> Stateful<Div>;

pub struct MuteButton {
    look: SwitchLook,
    /// How loudly you talk while muted, while you are in a call.
    level: Option<Entity<MutedVoiceLevel>>,
    _level: Option<Subscription>,
    _switches: Subscription,
}

impl MuteButton {
    pub fn new(
        look: SwitchLook,
        level: Option<Entity<MutedVoiceLevel>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut button = Self {
            look,
            level: None,
            _level: None,
            _switches: cx.observe_global::<VoiceSwitches>(|_, cx| cx.notify()),
        };
        button.follow(level, cx);
        button
    }

    /// Follows the call you are in, or none.
    pub fn follow(&mut self, level: Option<Entity<MutedVoiceLevel>>, cx: &mut Context<Self>) {
        if self.level.as_ref().map(Entity::entity_id) == level.as_ref().map(Entity::entity_id) {
            return;
        }
        self._level = level
            .as_ref()
            .map(|level| cx.observe(level, |_, _, cx| cx.notify()));
        self.level = level;
        cx.notify();
    }
}

impl Render for MuteButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = VoiceSwitches::get(cx).muted();
        let talking = self.level.as_ref().map_or(0., |level| level.read(cx).get());
        let button = (self.look)(muted, window, cx);
        muted_voice_cue(button, muted, talking, window, cx)
            .tip(if muted { "Unmute" } else { "Mute" })
            .on_click(|_, _, cx| VoiceSwitches::toggle_mute(cx))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::base::Root;
    use gpui_kit::{
        AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
        Render, Styled as _, TestAppContext, Window, div,
    };

    use super::MuteButton;
    use crate::call::{MutedVoiceLevel, VoiceSwitches};
    use crate::settings::AppSettings;

    /// Stands in for the dock or the call bar around the button.
    struct Host {
        button: Entity<MuteButton>,
        renders: Rc<Cell<usize>>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.renders.set(self.renders.get() + 1);
            div().size_full().child(self.button.clone())
        }
    }

    #[gpui_kit::test]
    fn talking_muted_redraws_the_button_and_not_what_holds_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            AppSettings::default().install(cx);
            VoiceSwitches::toggle_mute(cx);
        });
        let level = cx.new(|_| MutedVoiceLevel::default());
        let button =
            cx.new(|cx| MuteButton::new(|_, _, _| div().id("mute"), Some(level.clone()), cx));
        let host_renders = Rc::new(Cell::new(0));
        let button_redraws = Rc::new(Cell::new(0));
        let _count = cx.update(|cx| {
            let redraws = button_redraws.clone();
            cx.observe(&button, move |_, _| redraws.set(redraws.get() + 1))
        });
        let (_, cx) = cx.add_window_view(|window, cx| {
            let host = cx.new(|_| Host {
                button: button.clone(),
                renders: host_renders.clone(),
            });
            Root::new(host, window, cx)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let (host_before, button_before) = (host_renders.get(), button_redraws.get());

        // A second of talking muted, sampled at display rate.
        for step in 1..=60 {
            level.update(cx, |level, cx| level.set(step as f32 / 60., cx));
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }

        assert_eq!(host_renders.get() - host_before, 0);
        assert!(button_redraws.get() - button_before >= 60);
    }
}
