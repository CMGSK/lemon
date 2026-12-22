# Design

Lemon looks like frosted glass with sheets floating on it. This file holds the rules and the reasons behind them. For sizes and colours, read `crates/lemon-theme` or open Settings → Design system.

## Surfaces

From back to front:

1. **Window.** Translucent. The compositor blurs the desktop behind it.
2. **Sheet.** A large pane, such as the chat or a call.
3. **Raised.** A nearly opaque card above a sheet: popovers, menus, dialogs, call controls.
4. **Capsule and well.** A capsule marks what is selected. A well is a recessed group.

- Colours, corners and shadows come from `Tokens`. Components never hard-code them, so every theme works everywhere.
- Reuse a component from `lemon-components` before writing a new one. Consistency is the default, and exceptions need a reason.
- Popovers stay nearly opaque so they are readable over busy content.
- `theme.background` stays opaque because library dialogs paint it. `main.rs` opens the window with a clear `Root`, or that colour would hide the blur.
- GPUI can't blur its own content, so the app fades out under Settings instead of showing through.
- With glass off, every surface is opaque. This is for compositors that don't blur, and for legibility.

## Themes

- Light and dark themes are chosen separately, and System mode follows the desktop.
- Imported themes use the same tokens and get a readable text colour on the accent.
- `lemon_theme::install` passes the tokens to GPUI Kit, so library widgets match without being forked.
- A guild or user without a picture gets a colour worked out from its id or name, so it never changes.
- Lemon mode is a secret. Type "when life gives you lemons" in the composer.

## Layout

- The guild rail and channels sit on the bare glass. Content sits on one sheet.
- The user dock and the composer share a height and an inset, so they line up across the window.
- Headers move the window. Controls inside them use `press_guard`. There are no window buttons.
- Call controls appear in the dock and on the call screen, never in a bar over the chat.
- Mute and deafen show only during a call.
- Members of a voice channel are listed under it, never beside its name.

## Text and controls

- Use sentence case. Add a description only when the label isn't enough, and keep it to one short sentence.
- Each setting appears once.
- Don't show a control that does nothing. The exceptions are menu actions that aren't ready, which are disabled and muted, and the Profile form, which is locked.
- Destructive actions come last, after a separator, in red.
- Shrink small pictures with `picture::sized` first. The graphics card skips pixels, which leaves hair and thin lines speckled.

## Motion

| Length | For |
| --- | --- |
| `QUICK` | hovers, icons, the mention list |
| `STANDARD` | surfaces and rows |
| `EXPRESSIVE` | things that cross a pane |
| `SLIDE` | a new message |

- Motion eases out. A new message eases in and out, because it moves the whole chat.
- Leaving takes two thirds of the time of arriving.
- A closing surface gives focus back at once and ignores clicks.
- Only what happens in front of you moves. Loaded history and a channel you just opened appear in place.
- Switching channels, button presses and the message toolbar are instant.
- With Animations off, nothing moves. Only colour fades and icon swaps stay.
- Animate opacity and a few pixels of offset. Animate height only to close a gap, because the list measures that row on every frame.

## Chat

- Rows run edge to edge so the hover covers the full width.
- Day dividers and the welcome belong to the row below them, because the list only draws what is visible.
- An animated picture plays over its still. Swapping them makes the first hover blink.
- A video can't round its own corners, so a ring in the card's colour covers them.
- A reaction shows at once and is taken back if the request fails.

## Speed

- Anything that updates often is its own entity: the voice panel, the dock, the performance overlay, the sign-in lemon. Updating one must not redraw the main view.
- An animation that has ended asks for no more frames.
- Slow work, such as colouring code, runs on a background thread.
- Resting the pointer on a channel, guild or person fetches it, and the click reuses that request. Sweeping past fetches nothing.
- At launch, only the last guild and channel are fetched early. The API client doesn't handle rate limits, so a burst could get it throttled.
- Recent chats and guilds stay in memory with their scroll position and draft, then catch up when reopened.
- Smooth scrolling steps in `window.on_next_frame`, and `ChannelView::render` doesn't read `ListState` offsets. Either mistake makes GPUI redraw the whole list on every frame.
- `MainView` sets its image cache with `div().image_cache(…)`. The `image_cache(…)` element isn't active during prepaint, so pictures would blink.

## Not built yet

These need data the client doesn't have: a command palette, unread and mention badges, channel topics, and a typing indicator. Add each one together with its data.
