use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::*;

use super::ChannelView;
use super::row_key::RowKey;
use super::rows::build_message_row;

const HOVER_PLAY_DELAY: Duration = Duration::from_millis(120);
const MAX_ANIMATED_ROWS: usize = 64;

pub(super) struct AnimatedMessageRow {
    channel: WeakEntity<ChannelView>,
    index: usize,
    playing: bool,
    hovered: bool,
    hover_delay: Option<Task<()>>,
}

impl AnimatedMessageRow {
    fn set_index(&mut self, index: usize) {
        self.index = index;
    }
}

impl Render for AnimatedMessageRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(channel) = self.channel.upgrade() else {
            return Empty.into_any_element();
        };
        let playing = self.playing;
        let on_hover = cx.listener(|this, hovered: &bool, _, cx| {
            if this.hovered != *hovered {
                this.hovered = *hovered;
                cx.notify();
            }
            if *hovered {
                if this.playing || this.hover_delay.is_some() {
                    return;
                }
                this.hover_delay = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(HOVER_PLAY_DELAY).await;
                    let _ = this.update(cx, |this, cx| {
                        this.hover_delay = None;
                        if !this.playing {
                            this.playing = true;
                            cx.notify();
                        }
                    });
                }));
            } else {
                this.hover_delay = None;
                if this.playing {
                    this.playing = false;
                    cx.notify();
                }
            }
        });
        let this = channel.read(cx);
        let Some(entry) = this.timeline.get(self.index) else {
            return Empty.into_any_element();
        };
        let pose = this
            .row_motions
            .pose(&RowKey::of(&entry.delivery), window, cx);
        let row = build_message_row(this, &channel, entry, self.index, cx)
            .pose(pose)
            .playing(playing)
            .highlighted(self.hovered)
            .on_hover(on_hover);
        row.into_any_element()
    }
}

impl ChannelView {
    pub(super) fn sync_animated_rows(&self, cx: &mut App) {
        let mut animated = self.animated_rows.borrow_mut();
        if animated.is_empty() {
            return;
        }
        let mut live_indices = HashMap::with_capacity(animated.len());
        for index in 0..self.timeline.len() {
            if let Some(entry) = self.timeline.get(index)
                && entry.item.animates()
            {
                let key = RowKey::of(&entry.delivery);
                if animated.contains_key(&key) {
                    live_indices.insert(key, index);
                }
            }
        }
        animated.retain(|key, row| {
            let Some(&index) = live_indices.get(key) else {
                return false;
            };
            row.update(cx, |row, _| row.set_index(index));
            true
        });
    }
}

pub(super) fn animated_row(
    view: &Entity<ChannelView>,
    key: RowKey,
    index: usize,
    cx: &mut App,
) -> Entity<AnimatedMessageRow> {
    if let Some(row) = view.read(cx).animated_rows.borrow().get(&key) {
        return row.clone();
    }
    let channel = view.downgrade();
    let row = cx.new(|_| AnimatedMessageRow {
        channel,
        index,
        playing: false,
        hovered: false,
        hover_delay: None,
    });
    let mut rows = view.read(cx).animated_rows.borrow_mut();
    // The list is already borrowed here, so distance is counted in rows.
    if rows.len() >= MAX_ANIMATED_ROWS
        && let Some(farthest) = rows
            .iter()
            .max_by_key(|(_, row)| row.read(cx).index.abs_diff(index))
            .map(|(key, _)| key.clone())
    {
        rows.remove(&farthest);
    }
    rows.insert(key, row.clone());
    row
}
