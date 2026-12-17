# Design

Lemon's look is frosted glass over themed surfaces. Floating sheets sit on that glass, and the controls are drawn on the sheets. The code lives in `src/design/`. This file explains why it is built the way it is.

## Layers

From back to front:

1. **Window.** The compositor blurs the desktop behind a translucent `Tokens::window` fill. The window uses client decorations and is rounded to `WINDOW_RADIUS` when `Settings::rounded_edges` is on (default). Turning `Settings::rounded_edges` off zeroes `Tokens::radius` across the whole app — window corners, sheets, cards, avatars, embeds, images, pills, and controls all become cleanly square (`0px`). No ambient gradient glow is drawn behind it.
2. **Sheets** (`surface::sheet`). These are the large panes: chat, voice, and members. Each has a top rim light and a soft shadow, and they are separated by `GUTTER`.
3. **Raised surfaces** (`surface::raised`). These are nearly opaque cards that float above a sheet: the dock and the composer.
4. **Capsules and wells.** A capsule marks a selected or active control. A well is a recessed group of tools.

Every value comes from `Tokens` (`design/tokens.rs`). Components never hard-code colors, radii, or shadows.

## Themes

Lemon ships with a neutral default theme and all three Gruvbox contrast levels (`Hard`, `Medium`, `Soft`) for both Dark and Light modes (`DarkTheme` and `LightTheme` in `design/tokens.rs`), including palette-matched hyperlink colours (`Tokens::link`). `Settings::dark_theme` and `Settings::light_theme` are saved independently, so toggling Dark/Light in Appearance settings switches between your chosen dark and light themes.

Every floating surface — settings overlay, profile card (`profile_card.rs`), `@` mention picker (`mention_picker.rs`), stream stats & decoder badge (`stream_stats.rs`), and metrics HUD — uses `surface::raised` (`t.raised`, `t.card_radius()`, `t.float_shadow()`) and `Tokens` directly so themes and **Rounded edges** stay consistent across the entire app.

## Theme bridge

`design::install` maps the tokens onto gpui-kit's theme via `Theme::update` so `gpui-base` stays in sync (including scrollbar colors, corner radii, and `ScrollbarMode::Scrolling` with a 900ms idle debounce before fading out). Library widgets such as inputs, menus, dialogs, and the settings page then restyle themselves, so the redesign needed no forked components.

`theme.background` is kept opaque. Library dialogs and the settings page paint it, and text over the frosted window colour is hard to read. Only Lemon's own surfaces are translucent.

## Glass is a setting

`Settings::glass` defaults to on and is saved with the other settings. When it is off, `Tokens::new` sets every surface to full alpha, and the window background switches from blurred to opaque. This is for compositors that don't blur, and for anyone who wants plain surfaces for legibility.

The glass, light/dark, and frame-metrics toggles live exclusively in Settings → Appearance, keeping the window chrome uncluttered.

## Window chrome

The app draws its own frameless title bar area without window-control or quick-toggle buttons:

- Pane headers, the guild rail head, the members header, and the empty pane are all drag regions (`window_chrome::drag_region`), supporting drag-to-move and double-click-to-maximize.
- Controls inside a drag region use `press_guard` so a click doesn't start a window move.
- No minimize/maximize/close or quick-setting buttons float over headers, so `PaneHeader` uses its full width.

## Guild hues

Fluxer gives guilds no accent colour. `design::hue::of` hashes the guild id (FNV-1a) into a hue. The result is stable across sessions and machines, and it costs nothing to compute. The hue tints guild tiles without icons and user initials tiles.

## Layout

- **Navigation column.** The guild rail and channel list sit on the bare glass, without a sheet. The dock floats below them. This keeps the chrome light and lets the backdrop show through. The dock is lifted by `GUTTER`, the composer's inset in its sheet, and both are `BAR_HEIGHT` tall, so the user dock and the composer sit on one line across the window.
- **Guild header.** If the guild has a banner, the header is a rounded banner card. Otherwise it is a plain title that doubles as a drag region.
- **Channel names** are 15px medium in muted ink, and the selected one is semibold ink. At regular weight, Plex reads thin and faint on glass. Voice members are 13.5px medium, and category labels are 12px semibold in faint ink.
- **Selection.** The selected guild gets a spring-animated pill marker and no ring: a ring drawn over a server icon read as a border around the picture. The selected channel gets a capsule. Hover states are a faint ink wash.
- **Content.** Chat or voice sits in one sheet. Members, when open, sit in a second, narrower sheet.
- **Members** rows are 44px with 32px raised avatars, names at 14.5px medium in their top role colour, and the presence dot hanging just off the avatar corner. Offline members drop to half opacity and come back on hover. Section labels ("Online · 5") sit at the foot of their row, against the group they head. Every row keeps one height because the list is a `uniform_list`. The last eight channels' lists are remembered, so going back to a channel shows its members straight away while the server resyncs them. Only a channel never seen before shows the spinner.
- **Animated pictures** (GIF avatars and attachments) play in a layer over their still, never in its place. GPUI's `img` draws nothing for its first 200ms of loading, so swapping the source made the first hover blink.

## Timeline

- **Rows** run edge to edge across the chat sheet so the hover wash spans the full width (like Fluxer), while content stays inset 22px from each edge. A message that mentions you gets `accent_wash` with a 2px accent bar along the left edge.
- **Avatars** are raised rounded squares everywhere (`user_avatar::corner`), and rings around them follow the same curve. Like a guild tile, each sits on a `capsule_shadow` lift, with the bevel and edge drawn in a layer over the face so pictures catch the light too. A user with no picture gets their initial on a tile tinted by the hue of their name.
- **Composer** is a raised card (`CARD_RADIUS`, `BAR_HEIGHT` tall, inset `GUTTER` like the message rows) with no border or focus ring. Its buttons are the same `icon_button`s as the dock: attach on the left; media and mention on the right. An accent send button joins them only when there is something to send. It re-renders when that flips, not on every keystroke. Staged files sit on a tray above the text as tiles driven by `tray_physics`. Files dropped anywhere on the chat fall from the cursor, bounce, squash, shove their neighbours and slide into slots ordered by where they landed. That order is the send order. Removed tiles hop off and fade, and sending throws them all toward the chat. While files are dragged over the window, the composer glows accent, the chat under the cursor dims, and the tray opens on a dashed drop well. GPUI can't rotate images, so tiles never tilt; a fast fall stretches them instead. The composer re-renders every frame only while a tile is moving.
- **Names and times.** The name is semibold ink. The time next to it names the day too: "Today at 14:02", "Yesterday at 14:02", or "15/12/2026 14:02" for older days. It is worked out as the row renders, so "Today" becomes "Yesterday" overnight without reloading. A follow-up message shows its time in the avatar gutter on hover.
- **Day dividers** sit above the first message of each local day. Each one is a capsule saying "Today", "Yesterday" or the date, over a rule that fades toward the edges. A day change also ends a message group.
- **The welcome** ("#name" and "This is the very beginning of #name") sits above the first message once history has loaded to the start. An empty channel shows it too.
- **Embeds** are raised cards with no border and no colored stripe (`card_shadow`, a tight lift that avoids 8-bit dark-mode shadow banding). They are only as wide as their content, up to 432px, with 12px of padding. They show the site in small faint text (only when the embed names a provider, since the link above already names the site), the title in semibold ink, and the description muted. Media sits inset in the padding, rounded to `control_radius`. A video frame is a texture that can't round itself, so `embed_media` rounds every kind of media the same way: a ring in the card's `raised` fill covers the corners. Pictures in messages are rounded to 12px, and the image itself is rounded too, because `overflow_hidden` clips to a rectangle.
- **Video controls** sit on a shade that fades up from the clip's bottom edge. The buttons are round and highlight on hover. The seek and volume rails are rounded and filled in `accent`, with a white knob while hovered or held. The play button is a dark ringed disc that fills with `accent` under the pointer.
- **Mentions** in text are accent pills, matching the accent used for your own mention highlight.

The dividers and the welcome render as part of the row they sit above. The list is virtualised, so loading older history remeasures the old first row (which may lose its divider) and the new first row (which may gain the welcome).

## Voice

### Dock

`Dock` is the card under the channel list. It holds:

- **`VoicePanel`**, shown only during a call. Its first row has the connection status (Connecting, Voice connected, or Couldn't connect, coloured by state) with the call's length beside it, the channel and guild, a noise suppression toggle, and hang-up. Its second row is the room: up to five faces, ringed and playing their animated avatar while they speak, then "+N", with a waveform that moves while anyone talks. Clicking the room shows the call. Screen share and stream settings sit beside it as square tiles.
- **`UserDock`**, which is always shown. It has the user's avatar and menu, and settings. Mute and deafen appear only during a call, because they act on the call and have no meaning outside one.

The quick actions map one-to-one onto what `VoiceCall` supports. Camera, activities, and soundboard are left out because Lemon has no backend for them. A button that does nothing would be worse than no button.

### Who is in a channel

Every voice channel lists its members directly underneath it in the sidebar — occupants never collapse onto the side of the channel row. Each member is an unboxed 28px line: a 20px avatar lined up with the channel name above it, and the name in muted ink. Nothing is filled, including your own line. When someone is streaming (`self_stream` or an active stream in your call), a red `LIVE` pill sits at the right edge of their row. In the call you are joined to, speaking brightens the speaker's name, plays their avatar if it is animated, and adds a green rounded-square ring around their face. The dock's faces and the member cards play it too. Hover is the only wash.

### The call lives in the dock

There is no call bar over the chat. The call appears in one place, the dock, so its controls are never shown twice.

### Call screen

`VoiceView` uses the same floating surface language as chat:

- **Member cards** (`voice_member_card.rs`) sit on `t.well` with `CARD_RADIUS` and a subtle top rim (`t.edge()`), `t.online` speaking rings, a raised name pill, a `LIVE` pill matching the sidebar, and an accent "Watch stream" action.
- **Call controls** (`call_controls.rs` & `stream_volume.rs`) float in a centered `raised` dock (`BAR_HEIGHT` tall, inset `GUTTER` from the bottom edge so it aligns across the window with `UserDock` and the chat composer). Mute, deafen, and share use borderless tinted icon buttons (plus the stream settings menu), separated by a hairline from a solid `t.danger` disconnect button and — while watching a stream — a red-tinted **Stop watching stream** button right beside it. Stream volume sits in a matching floating card on the right when the watched stream has audio, built on `gpui_base::Slider` with a thin 4px track, 12px thumb, tabular percentage readout, mouse-wheel adjustment, and auto-unmute on drag.
- **Stats for nerds** (`stream_stats.rs`) is a live telemetry HUD toggled from `VoiceView`'s `PaneHeader` tool slot (matching the chat header's members button) or by clicking the top-left decoder badge (`GPU · AV1 · ...`), with an inline close button inside the card header. It shows status pills (`GPU`/`CPU`, `DMA-BUF`/`SYS MEM`, codec), a 2×2 grid of 36-sample sparkline cards (FPS, Bitrate, Decode time, Jitter), a 4-stage visual frame pipeline (`Recv → Submit → Decode → Shown`), health counter chips (Dropped, Freezes, Packet loss), and compact decoder/audio/connection details.

## Context menus

Right-click menus (`components/context_menu/`) stay on gpui-kit's `PopupMenu`, which handles keyboard navigation, dismissal and placement. `style.rs` draws each row itself:

- **Rows.** A sentence-case label on the left and its Lucide icon on the right, with 7px of padding above and below, so a row is taller than the library default. Every menu goes through `card`, which sets a 220px minimum width.
- **Groups.** Separators split each menu by kind of action: changing the message, copying it, destroying it. Destructive actions come last, after their own separator, in `t.danger` with a red icon.
- **Placeholders.** Actions the app can't do yet stay in the menu, disabled and drawn in muted ink. A disabled destructive row is muted too, so it doesn't look ready to use.

## Performance

The redesign must not cost frames, so:

- `VoicePanel` and `Dock` are their own entities. Speaking changes, the call clock, and member changes re-render only the panel, never the dock or `MainView`.
- The call clock ticks once a second.
- The waveform animates only while someone is talking and is static otherwise. The live dot is static.
- Blur is done by the compositor, not by the app.
- **Frame metrics HUD** (`components/perf_hud.rs`): toggled via **Frame metrics** in Settings → Appearance (`Settings::metrics`). When open, it polls `gpui-fast`'s `window.frame_duration_snapshot()` at 4 Hz to show live FPS, a 48-bar frame-interval sparkline, present interval p50/p95/max, draw CPU p50/p95/max, and dirty-to-present p95, with a reset button for isolated scroll runs. When off, the HUD entity doesn't exist and costs zero frames.

## Fetching ahead

The app should feel instant, so it fetches what you are about to open and keeps what you just left. It does this without startup prefetching: the API client has no rate-limit handling, so a burst of requests at launch could get it throttled.

- **Pointing is intent.** When the pointer rests for 90ms on a text channel, a guild or someone's name or avatar, the app starts fetching that channel's newest messages, that guild's channels and roles, or that profile. A click then finds the result already in. If the pointer just sweeps across a list, nothing is fetched. `prefetch::Intent` handles the settling.
- **One request, shared.** `prefetch::request` sends the request on the API runtime and hands out a `Pending` that anyone can await or peek. `prefetch::Prefetch` keeps the recent ones by key, so the hover and the click share one request. A result is reused while it is fresh: 30s for messages, 60s for channels, two minutes for profiles. A failed request is sent again.
- **No loading frame.** `prefetch::deliver` applies a result that has already landed in the same call. Opening a channel whose messages are in never draws a spinner, not even for one frame.
- **Stale while fresh.** Coming back to a guild shows the channels last seen straight away while they refresh.
- **Kept, not rebuilt.** The last eight chats are kept along with their scroll position, draft and loaded history. The last eight guilds keep their roles and member lists. Going back to a chat catches it up against its newest page. Missed messages are added, deleted ones removed and edited ones redrawn. If too much is missing to fill in, the chat starts over from the newest page. Live messages still reach kept chats, and each live event drops that channel's cached page.
- `lookahead.rs` lists what is fetched ahead. `remembered.rs` is the small most-recent-first store behind it.

- **Fetching ahead on launch.** When the app reopens, it restores the last text channel you had open (scoped to your instance and account, saved in `Settings::last_chat`) and warms that guild's channels and that channel's newest page in parallel with the guild list. Voice channels are never auto-joined on launch.
- **Smooth scrolling.** `SmoothScroll` (`components/smooth_scroll.rs`) wraps every scrollable pane — chat timeline, channel list, member list, guild rail, profile card and mention picker — using `gpui-scroll`'s zero-dependency `ScrollPhysics` (configured with `default-features = false` so it works with `gpui-fast`). Discrete mouse-wheel ticks glide smoothly with immediate direction reversal; continuous trackpad pixel deltas stay 1:1 without double-inertia; turning `Settings::smooth_scroll` off (in Appearance settings) or enabling system reduced motion snaps immediately; and `ListState` row measurements or history prepends preserve the active glide while scrollbar drags or programmatic jumps cancel it. Stepping runs inside `window.on_next_frame` (rather than `window.request_animation_frame()` during prepaint) and `ChannelView::render` reads a cached `scrolled_up` flag rather than querying `ListState` offsets during render, so `gpui-fast` keeps its GPU-composited scroll layer active instead of bypassing it on every frame.
- **Image cache in prepaint.** `MainView` uses `div().image_cache(self.images.clone())` rather than `image_cache(...)`, because `ImageCacheElement::prepaint` doesn't push the cache onto `window.image_cache_stack`. Keeping the cache active through prepaint prevents retained views and virtualised rows (such as the guild banner on first hover) from missing `ImageLru` and blinking for a frame.

## Settings

The settings overlay (`components/settings_overlay/`) is built directly on `Tokens` instead of gpui-kit's generic `Settings` shell:

- **Shell.** A centered floating `SHEET_RADIUS` card on `t.raised` with `float_shadow` over a translucent scrim (no hard border), stretching to the window height (`viewport.height - 108px`, clearing the window controls) and up to `1360px` wide, split into a recessed 248px navigation rail on the left and a centered, smooth-scrolled content column (`max_w(740px)`) on the right.
- **Navigation.** Top "Back to chats" link, a live search field that filters rows across every page, quiet section headings ("Your Account", "App Settings"), icon + label rows with Lemon's `capsule` highlight on the active page (no trailing chevrons), and a compact user footer with an `Esc` hint.
- **Grouped cards.** Each section renders a quiet heading over a `CARD_RADIUS` card with inset hairline dividers between rows. Every row pairs a title and muted description on the left with a native control on the right: segmented `Light | Dark` pill, spring-animated accent toggle switch for Frosted glass, well-styled device/rewrite dropdowns with refresh and reset icons, and accent-themed volume sliders (`slider_bar = tokens.accent`).

## Left out

The exploratory prototype had features the client has no data for yet:

- a command palette (Ctrl+K);
- unread and mention badges, and channel topics;
- reactions under messages;
- a typing indicator;
- code blocks with a language label and copy button (the markup parser has no code spans);
- names coloured by role (messages don't carry the author's roles);
- a hover toolbar with react, reply and pin.

None of these were ported, because a control with nothing behind it is worse than none. Add each one along with its data, using the prototype's look.
