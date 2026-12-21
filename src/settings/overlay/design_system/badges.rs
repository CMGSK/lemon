use gpui_kit::*;

use super::example::Example;
use super::group::Group;
use lemon_components::badge::Badge;
use lemon_components::control::Tone;

pub(super) const GROUP: Group = Group {
    title: "Badges",
    terms: &["tag", "label", "live", "key"],
    examples,
};

fn examples(_: &mut Window, _: &mut App) -> Vec<AnyElement> {
    vec![
        Example::new("Tones")
            .child(Badge::new("Neutral"))
            .child(Badge::new("Accent").tone(Tone::Accent))
            .child(Badge::new("Online").tone(Tone::Online))
            .child(Badge::new("Idle").tone(Tone::Idle))
            .child(Badge::new("Danger").tone(Tone::Danger))
            .into_any_element(),
        Example::new("Special")
            .note("A live stream, a keyboard key and a label over a picture.")
            .child(Badge::live())
            .child(Badge::key("Esc"))
            .child(Badge::over_media("GIF"))
            .into_any_element(),
    ]
}
