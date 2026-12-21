use std::time::Duration;

use gpui_kit::*;

use super::presence;

pub struct Lingering<T> {
    pub value: T,
    pub amount: f32,
    pub leaving: bool,
}

pub fn linger<T: Clone + 'static>(
    key: impl Into<ElementId>,
    value: Option<T>,
    duration: Duration,
    window: &mut Window,
    cx: &mut App,
) -> Option<Lingering<T>> {
    let key = key.into();
    let kept = window.use_keyed_state((key.clone(), "kept"), cx, |_, _| None::<T>);
    let leaving = value.is_none();
    let amount = presence(key, !leaving, duration, window, cx);
    kept.update(cx, |kept, _| {
        let Some(amount) = amount else {
            *kept = None;
            return None;
        };
        if value.is_some() {
            *kept = value;
        }
        kept.clone().map(|value| Lingering {
            value,
            amount,
            leaving,
        })
    })
}
