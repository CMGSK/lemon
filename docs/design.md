# Design

Lemon's look is frosted glass over themed surfaces. Floating sheets sit on that glass, and the controls are drawn on the sheets. The code lives in `crates/lemon-theme/`. This file explains why it is built the way it is.

## Layers

From back to front:

1. **Window.** The compositor blurs the desktop behind a translucent `Tokens::window` fill. The window uses client decorations rounded to `WINDOW_RADIUS`. `Settings::rounded_edges` (on by default) controls `Tokens::radius` for chat content only — embeds, photos, media frames, and attachments become cleanly square (`0px`) when off, while the window, sheets, dock, composer, controls, toggles, pills, and bars keep their rounded shape (`sheet_radius`, `card_radius`, `control_radius`). No ambient gradient glow is drawn behind it.
2. **Sheets** (`surface::sheet`). These are the large panes: chat and voice. Each has a top rim light and a soft shadow, and they are separated by `GUTTER`.
3. **Raised surfaces** (`surface::raised`). These are nearly opaque cards that float above a sheet: the dock and the composer.
4. **Capsules, wells, and raised buttons.** A capsule marks a selected or active control. A well is a recessed group of tools. Shared action buttons are `Button` and `IconButton` in `lemon-components/src/button/`.

Every value comes from `Tokens` (`lemon-theme/src/tokens/mod.rs`). Components never hard-code colors, radii, or shadows.

## Themes

Lemon ships with a neutral default theme and all three Gruvbox contrast levels (`Hard`, `Medium`, `Soft`) for both Dark and Light modes (`DarkTheme` and `LightTheme` in `lemon-theme/src/tokens/mod.rs`), including palette-matched hyperlink colours (`Tokens::link`). Users can also import community themes from Open VSX (`.vsix` unpacked in pure Rust with `"include"` inheritance) or local/pasted VS Code and Lemon JSON/JSONC files (`lemon-theme/src/tokens/import/`, **Add theme** modal in Settings → Appearance). Imported `CustomTheme` entries are stored in `Settings::custom_themes` with independent dark and light selections (`active_dark_custom` / `active_light_custom`), automatic contrast-checked `accent_ink`/`accent_text`, and full frosted-glass support. `Settings::dark_theme` and `Settings::light_theme` are saved independently, so switching Mode in Appearance swaps between your chosen dark and light themes. Mode defaults to System, which follows the desktop's light or dark preference (the XDG portal on Linux) live through `AppSettings::follow_system`; picking a theme only leaves System when the theme is the other mode. The default light theme is warm "lemon paper": sand window, cream sheets, brown-black ink.

Appearance opens with a **Theme** card: a System / Light / Dark mode row, then the themes of that mode. In System mode a Light / Dark switcher picks which of the two lists to show. Above the list sit a quiet **Add theme** button (plus an inline filter when more than six themes are installed), and below it a 3-column grid of compact palette cards. Each card shows an abstract mini-window swatch of its window, sheet, ink, and accent colors; clicking a card applies it immediately to the selected mode without leaving System mode, and imported cards reveal a hover delete button.

There is one more, kept secret: type "when life gives you lemons" in the composer (case and punctuation don't matter) and the app turns into Lemon mode (`lemon-theme/src/tokens/lemon.rs`). The draft lights up lemon yellow once it says the words, and Enter pours instead of sending (`chat/lemon_phrase.rs`). Juice floods up over the window with a sloshing surface, foam and bubbles, the theme changes while everything is covered, and the juice drains away under gravity to show the new look (`lemonade/flood`). Eight lemons then tumble into the pile. It is acid yellow with a clashing hot pink, and every sheet, card and capsule becomes a cut-out sticker with a brown outline and a hard, unblurred drop shadow. The UI font becomes Homemade Apple (`crates/lemon-theme/fonts/HomemadeApple-Regular.ttf`, Apache 2.0), a loopy cursive scrawl chosen by `lemon_theme::fonts::sans` in `lemon_theme::install`. It has a single weight and covers Latin-1, so Spanish accents and ¿¡ are drawn in the same hand. It ignores glass. Typing in the composer drops a lemon behind the rail and channels for every keystroke that adds text (`lemonade/juice`). The lemons tumble, knock into each other and pile up above the dock. Once 60 are in, the oldest is squeezed flat to make room for each new one. The physics (`lemonade/juice/pile.rs`) treats lemons as circles at 240 steps a second. Touching lemons that lie still for half a second fall asleep together, so a quiet pile stops redrawing. A knock, a moving neighbour or a squeeze wakes them. Lemons are GPU sprites (`lemonade/juice/sprite.rs`): each layer (rind, peel, leaf, shine) is an SVG rasterized into the atlas once, and every frame only moves, turns and stretches those tiles. It stands still while the window is unfocused. Saying "make lemonade" pours it out again, with paler, fizzier lemonade. Picking any theme or mode in Appearance also turns it off.

Every floating surface — settings overlay, profile card (`members/profile_card.rs`), `@` mention picker (`mention_picker.rs`), stream stats & decoder badge (`stream/stats/`), and metrics HUD — uses `surface::raised` (`t.raised`, `t.card_radius()`, `t.float_shadow()`) and `Tokens` directly so themes stay consistent across the entire app.

## Theme bridge

`lemon_theme::install` maps the tokens onto gpui-kit's theme via `Theme::update` so `gpui-base` stays in sync (including scrollbar colors, corner radii, and `ScrollbarMode::Scrolling` with a 900ms idle debounce before fading out). Library widgets such as inputs, menus, dialogs, and the settings page then restyle themselves, so the redesign needed no forked components.

`theme.background` is kept opaque. Library dialogs and the settings page paint it, and text over the frosted window colour is hard to read. Only Lemon's own surfaces are translucent. gpui-kit's root also paints `theme.background` across the whole window, so `main.rs` opens the window with a clear `Root` of its own. Otherwise that opaque fill would sit under the frost and hide the blur.

## Glass is a setting

`Settings::glass` defaults to on and is saved with the other settings. The frost levels are four constants in `lemon-theme/src/tokens/mod.rs` (`DARK_WINDOW`, `DARK_SHEET`, `LIGHT_WINDOW`, `LIGHT_SHEET`), shared by every theme, imported ones included. Sheets stack on the window frost, so they stay thin, and the stack still shows the desktop. The composer, the user dock and embed cards paint `Tokens::bar`, the raised colour thinned under glass. The selected-row capsule is a faint lift of the ink colour (an imported theme's own selection colour at half alpha) with a soft shadow, so it reads as part of the glass rather than a solid button. Where a choice moves within one control (segmented selectors, the settings sidebar, the channel list), the capsule glides to the new item on a critically damped spring (`lemon-theme/src/motion/glide.rs`) rather than jumping; it snaps when Animations is off. Settings takes the whole window, as the app does: its sidebar rests on the window frost and its content on a sheet. GPUI cannot blur what it painted itself, so the app fades out underneath (`lemon-components/src/overlay/cover.rs`) rather than showing sharp through the glass, and a watched stream hides its native surface while `PageCovered` is set. Popovers keep the near-opaque `raised` so they stay readable over busy content. When glass is off, `Tokens::new` sets every surface to full alpha, and the window background switches from blurred to opaque. This is for compositors that don't blur, and for anyone who wants plain surfaces for legibility.

The glass and light/dark controls live only in Settings → Appearance and the performance overlay in Settings → Advanced, keeping the window chrome uncluttered.

## Window chrome

The app draws its own frameless title bar area without window-control or quick-toggle buttons:

- Pane headers, the guild rail head, the members header, and the empty pane are all drag regions (`window_chrome::drag_region`), supporting drag-to-move and double-click-to-maximize.
- Controls inside a drag region use `press_guard` so a click doesn't start a window move.
- No minimize/maximize/close or quick-setting buttons float over headers, so `PaneHeader` uses its full width. Its icon is a bare glyph and its tools are a bare row of 34px `tool_button`s on the trailing edge that light to ink while on, so new tools line up beside the members button instead of filling a pill. A hairline runs under it and meets the member column's divider.

## Guild hues

Fluxer gives guilds no accent colour. `lemon_theme::tokens::hue::of` hashes the guild id (FNV-1a) into a hue. The result is stable across sessions and machines, and it costs nothing to compute. The hue tints guild tiles without icons and user initials tiles.

## Layout

- **Navigation column.** The guild rail and channel list sit on the bare glass, without a sheet. A hairline divides the rail from the channels. The channel list is resizable from 200 to 440px by a grip in the gutter on its trailing edge (`shell/sidebar_resize.rs`), which shows a line on hover; the width is saved as `Settings::sidebar_width`, and double-clicking the grip restores the 252px default. The dock floats below them. This keeps the chrome light and lets the backdrop show through. The dock is lifted by `GUTTER`, the composer's inset in its sheet, and both are `BAR_HEIGHT` tall, so the user dock and the composer sit on one line across the window.
- **Guild header.** If the guild has a banner, the header is a rounded banner card. Otherwise it is a plain title that doubles as a drag region.
- **Channel names** are 15px medium in muted ink, and the selected one is semibold ink. At regular weight, Plex reads thin and faint on glass. Voice members are 13.5px medium, and category labels are 12px semibold in faint ink.
- **Selection.** The selected guild gets a spring-animated pill marker and no ring: a ring drawn over a server icon read as a border around the picture. The selected channel gets a capsule. Hover states are a faint ink wash.
- **Content.** Chat or voice sits in one sheet. Members, when open, sit in a column inside the chat sheet, under its header and behind a hairline, so the header keeps its full width and its tools stay put. `MemberDrawer` (`members/member_drawer.rs`) slides and fades that column on a spring while keeping it at a fixed inner width so rows never squish during the transition. `ProfileCard` pops out on a directional spring from whichever side of the clicked trigger it opens on, and clicking the same trigger again toggles it closed cleanly. Other floating surfaces fade in and out as [Motion](#motion) describes.
- **Members** rows are 44px with 32px raised avatars, names at 14.5px medium in their top role colour, and the presence dot hanging just off the avatar corner. Offline members drop to half opacity and come back on hover. Section labels ("Online · 5") sit at the foot of their row, against the group they head. Every row keeps one height because the list is a `uniform_list`. The last eight channels' lists are remembered, so going back to a channel shows its members straight away while the server resyncs them. Only a channel never seen before shows the spinner.
- **Animated pictures** (GIF avatars and attachments) play in a layer over their still, never in its place. GPUI's `img` draws nothing for its first 200ms of loading, so swapping the source made the first hover blink.
- **Small pictures** (avatars, server icons, custom emoji) go through `lemon_components::picture::sized`, which shrinks them to the exact pixels they cover before they reach the graphics card. The card shrinks in one step and skips pixels, which left hair and thin lines speckled.

## Motion

Things that come and go say so in under a quarter of a second, and everything the hand does all day stays instant. The tools live in `lemon-theme/src/motion`, `lemon-components/src/overlay` and `lemon-components/src/reveal`.

- **Lengths.** `QUICK` (120ms) is for small and typed things: hover fades, icon swaps, the mention list. `STANDARD` (180ms) is for a surface or a row. `EXPRESSIVE` (240ms) is for something that crosses the pane, like call tiles. `SLIDE` (280ms) is for a new message.
- **Curve.** Timed motions ease out (`motion::ease_out`), so they answer the click at once and land softly. A new message is the exception: it moves the whole chat, so it eases in and out (`motion::ease_in_out`). Springs are kept for the pill, the member drawer and the profile card's entrance. Hovers never bounce.
- **Leaving takes two thirds of arriving** (`motion::leaving`). Nobody waits for something they dismissed.
- **A closing surface is already closed.** Focus goes back at once, and the fading surface ignores clicks and lets them through around it (`Appear`, `Leaving`, `shield`). Opening it again turns the fade around from where it was.
- **A new message slides the chat up.** Its room opens at the foot of the list, so it rises from behind the composer and fades in on the same curve while everything above moves with it (`chat/row_arrival.rs`). It only plays while you are at the bottom of the chat.
- **Rows close their gap.** A deleted message fades while the row beside it holds its height and lets go (`chat/row_gap.rs`). A name under a voice channel opens and closes its own row (`channel_list/voice_row.rs`). Call tiles glide to their new place while the one that left fades where it was (`call/tile_grid.rs`). Resizing the window never animates.
- **Only what happens in front of you moves.** A channel that just opened, history that loads and messages caught up after a reconnect appear in place. A picture fades in when it had to load, not when it was already there.
- **Instant on purpose:** the message toolbar, the selection in the mention list, switching channels and button presses.
- **Animations off** in Settings → Appearance makes all of it instant (`Settings::animations`, synced with GPUI's `reduce_motion`). Only the colour fades on hover and the mute and copy icons stay, because nothing moves in them. A motion that ended asks for no more frames.

Animate opacity and a few pixels of offset. Animate height only where a gap must close, because the list measures that row again on every frame. GPUI can't scale or blur a whole element.

## Timeline

- **Rows** run edge to edge across the chat sheet so the hover wash spans the full width (like Fluxer), while content stays inset 22px from each edge. A message that mentions you gets `accent_wash` with a 2px accent bar along the left edge.
- **Avatars** use `Settings::avatar_shape` (`Square`, `Squircle`, or `Circle`, defaulting to `Squircle`) via `lemon_components::avatar::corner`, independent of `Settings::rounded_edges`. Rings drawn around an avatar follow the same curve at their own size. Like a guild tile, each sits on a `capsule_shadow` lift, with the bevel and edge drawn in a layer over the face so pictures catch the light too. A user with no picture gets their initial on a tile tinted by the hue of their name.
- **Composer** is a raised card (`CARD_RADIUS`, `BAR_HEIGHT` tall, inset `GUTTER` like the message rows) with no border or focus ring. Its buttons are the same `icon_button`s as the dock: attach on the left; media and mention on the right. An accent send button joins them only when there is something to send. It re-renders when that flips, not on every keystroke. Staged files sit on a tray above the text as tiles driven by `tray_physics`. Files dropped anywhere on the chat fall from the cursor, bounce, squash, shove their neighbours and slide into slots ordered by where they landed. That order is the send order. Removed tiles hop off and fade, and sending throws them all toward the chat. While files are dragged over the window, the composer glows accent, the chat under the cursor dims, and the tray opens on a dashed drop well. GPUI can't rotate images, so tiles never tilt; a fast fall stretches them instead. The composer re-renders every frame only while a tile is moving.
- **Names and times.** The name is semibold ink. The time next to it names the day too: "Today at 14:02", "Yesterday at 14:02", or "15/12/2026 14:02" for older days. It is worked out as the row renders, so "Today" becomes "Yesterday" overnight without reloading. A follow-up message shows its time in the avatar gutter on hover.
- **Day dividers** sit above the first message of each local day. Each one is a capsule saying "Today", "Yesterday" or the date, over a rule that fades toward the edges. A day change also ends a message group.
- **The welcome** ("#name" and "This is the very beginning of #name") sits above the first message once history has loaded to the start. An empty channel shows it too.
- **Embeds** are raised cards with no border and no colored stripe (`card_shadow`, a tight lift that avoids 8-bit dark-mode shadow banding). They are only as wide as their content, up to 432px, with 12px of padding. They show the site in small faint text (only when the embed names a provider, since the link above already names the site), the title in semibold ink, and the description muted. Media sits inset in the padding, rounded to `t.radius(CONTROL_RADIUS)`. A video frame is a texture that can't round itself, so `embed_media` rounds every kind of media the same way: a ring in the card's `raised` fill covers the corners. Pictures in messages are rounded to 12px, and the image itself is rounded too, because `overflow_hidden` clips to a rectangle.
- **Video controls** float over the clip in dark ringed pills inset 8px from its edges. The top-left pill holds mute and the volume slider at every width, and "Open in browser" sits in a matching 36px ringed disc in the top-right corner. The bottom pill holds play, the time, a seek track, and fullscreen, keeping only the time that fits the clip's width (`clip_controls::Fit`): under 180px it drops the time, from 180px it shows elapsed time, and from 280px it shows elapsed and total length. So a narrow portrait clip keeps both volume control and a usable seek track instead of cutting off. The buttons are round and highlight on hover. While the clip plays, the controls fade in with the pointer and out when it leaves, and stay while a slider is held. The seek and volume rails are rounded and filled in `accent`, with a white knob while hovered or held. The play button is a dark ringed disc that fills with `accent` under the pointer.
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

- **Member cards** (`call/member_card.rs`) sit on `t.well` with `CARD_RADIUS` and a subtle top rim (`t.edge()`), `t.online` speaking rings, a raised name pill, a `LIVE` pill matching the sidebar, and an accent "Watch stream" action.
- **Call controls** (`call/controls.rs` & `stream/volume.rs`) float in a centered `raised` dock (`BAR_HEIGHT` tall, inset `GUTTER` from the bottom edge so it aligns across the window with `UserDock` and the chat composer). Mute, deafen, and share use borderless tinted icon buttons (plus the stream quality panel, `stream/share_menu.rs`: one popover with a segmented picker each for resolution, frame rate and encoder, choices above the server limit dimmed. Picks are saved in `Settings::stream` and also live under Voice & Audio → Screen share; a call lowers them to its server's limits without forgetting them), separated by a hairline from a solid `t.danger` disconnect button and — while watching a stream — a red-tinted **Stop watching stream** button right beside it. Stream volume sits in a matching floating card on the right when the watched stream has audio, built on `gpui_base::Slider` with a thin 4px track, 12px thumb, tabular percentage readout, mouse-wheel adjustment, and auto-unmute on drag.
- **Stats for nerds** (`stream/stats/` & `stream/stats/frame_pipeline.rs`) is a live telemetry HUD toggled from `VoiceView`'s `PaneHeader` tool slot (matching the chat header's members button) or by clicking the top-left decoder badge (`GPU · AV1 · ...`), with an inline close button inside the card header. It shows status pills (`GPU`/`CPU`, `DMA-BUF`/`SYS MEM`, codec), a 2×2 grid of 36-sample sparkline cards (Frame rate, Bitrate, Decode latency, Jitter), a split-sparkline **Frame pipeline** card (`Received → Decoded → Shown` with shared scale, per-stage age, and `FLOWING`/`LAGGING`/`STALLED` status), health counter chips (Dropped, Freezes, Packet loss), and compact decoder/audio/connection details.
- **Picture-in-Picture** (`stream/pip.rs`, sharing `StreamVideo` in `stream/video.rs`) keeps a watched screen share playing in a draggable `raised` card floating across the app window whenever you leave the call pane. Handing the existing `StreamVideo` entity between `VoiceView` and `StreamPip` keeps the live video subscription and native composition surface intact without a blink. The header bar shows the streamer's name with mute, return-to-call, and stop-watching buttons, dragging snaps on a spring to the nearest of the four window corners, clicking the video returns to the call, and modal overlays draw above it via GPUI's deferred composition layer without detaching the surface.

## Context menus

Right-click menus (`context_menu/`) stay on gpui-kit's `PopupMenu`, which handles keyboard navigation, dismissal and placement. `style.rs` draws each row itself:

- **Rows.** A sentence-case label on the left and its Lucide icon on the right, with 7px of padding above and below, so a row is taller than the library default. Every menu goes through `card`, which sets a 220px minimum width.
- **Groups.** Separators split each menu by kind of action: changing the message, copying it, destroying it. Destructive actions come last, after their own separator, in `t.danger` with a red icon.
- **Placeholders.** Actions the app can't do yet stay in the menu, disabled and drawn in muted ink. A disabled destructive row is muted too, so it doesn't look ready to use.

## Sign-in

`auth/login/` places a full-height frosted left pane (460px wide, inset by `GUTTER`, with the Lemon brand mark at the top and a centered 360px form stack) over a dedicated full-window dithered 3D lemon stage (`stage.rs`). `shading.rs` computes an 8-tone dimpled citrus peel, a 5-tone curled leaf with central midrib, a 3-tone woody stem, 3-point studio lighting (dual-lobe specular sheen/glint, Fresnel rim, warm floor bounce), and a reactive cast shadow; `dither.rs` maps those through an 8×8 Bayer matrix with integer-hashed grain onto a single GPU dynamic texture with sparse dirty-cell clearing and dirty-row uploads. `light.rs` drives the pointer lamp with damped spring physics, a decaying comet wake, click-to-ripple shockwaves, and tactile poke wobble — stepped directly inside the stage canvas so mouse movement never re-renders the login form.

The form is built from the app's own parts and fades in over 280ms (`steps.rs`):

- **Server.** A header (`server.rs`) shows the server the way the guild rail does: a 42px squircle tile, its name, and a status line with a dot and the latency of a live `.well-known` probe (`probe.rs`). The tile and name come from the discovery document's `app_public.branding` (`fluxer-model/src/instance/identity.rs`): the icon, symbol, logo or favicon, whichever is set first. Unbranded servers get initials on their hue. A raised `button::icon_tile` pencil button turns the header into a field with a Connect segment, and so does a server that fails discovery.
- **Credentials.** Username and password share one well card (`field.rs`). The focused row lights up and its icon turns to ink, never the accent. Clicking anywhere in a row focuses its input. Enter in the username moves to the password. The password row has a show/hide toggle and warns while Caps Lock is on. "Keep me signed in" is a settings-style row with the app's switch.
- **Button.** "Sign in" uses `button::primary` / `button::primary_busy` (`action.rs`) with an accent-calibrated raised bevel and drop shadow. "Forgot your password?" sits under the form as a quiet text link and opens the server's web login.
- **Code.** Six boxes (`code.rs`) sit over one hidden input, so pasting a whole code works. The current box is a raised capsule. The code sends itself on the sixth digit, and "Use a different account" goes back.
- **Failures** show in a borderless danger strip at the top of the form (`notice.rs`), and the form shakes once. Empty fields fail locally without a request.
- **Signing in.** The sheet fades and slides left over 260ms while the light swings to face the lemon. Then the main view takes over and the lemon dissolves into it (`reveal.rs`): cells fall away from the middle outward over 950ms in a dithered order, each with a bright rim as it goes. The burst is its own view, so its frames redraw only itself, and it counts time drawn rather than time passed: a slow frame while the main view loads slows it down instead of making it jump.
- **Starting up.** While a saved session signs back in, `splash` shows the same lemon with the light orbiting it.
- Reduce motion snaps the light to the pointer and stops the orbit, the entrance, the shake, the leave and the dissolve.

## Performance

The redesign must not cost frames, so:

- `VoicePanel` and `Dock` are their own entities. Speaking changes, the call clock, and member changes re-render only the panel, never the dock or `MainView`.
- The call clock ticks once a second.
- The waveform animates only while someone is talking and is static otherwise. The live dot is static.
- Blur is done by the compositor, not by the app.
- Code blocks are coloured on a background thread and drawn plain until then. The three languages used last keep their highlighter, because creating one takes up to 40 ms.
- **Performance overlay** (`shell/perf_hud/`): toggled in Settings → Advanced (`Settings::metrics`) and drawn above everything, settings and popups included. `pacing.rs` reads GPUI's frame journal four times a second and keeps separate numbers per display: FPS, a graph of the slowest frame in each quarter second measured in refreshes, frame times, and late frames (over 1.5 refreshes) by who held them up. `usage/` reads CPU, memory and GPU use from `/proc` once a second on a background thread, and rows the system doesn't report stay hidden. `card.rs` draws it from the same `lemon_components::stat` pieces as Stats for nerds. It can be collapsed, started over and saved as a text report. When off, the entity doesn't exist and costs nothing.

## Fetching ahead

The app should feel instant, so it fetches what you are about to open and keeps what you just left. It does this without startup prefetching: the API client has no rate-limit handling, so a burst of requests at launch could get it throttled.

- **Pointing is intent.** When the pointer rests for 90ms on a text channel, a guild or someone's name or avatar, the app starts fetching that channel's newest messages, that guild's channels and roles, or that profile. A click then finds the result already in. If the pointer just sweeps across a list, nothing is fetched. `prefetch::Intent` handles the settling.
- **One request, shared.** `prefetch::request` sends the request on the API runtime and hands out a `Pending` that anyone can await or peek. `prefetch::Prefetch` keeps the recent ones by key, so the hover and the click share one request. A result is reused while it is fresh: 30s for messages, 60s for channels, two minutes for profiles. A failed request is sent again.
- **No loading frame.** `prefetch::deliver` applies a result that has already landed in the same call. Opening a channel whose messages are in never draws a spinner, not even for one frame.
- **Stale while fresh.** Coming back to a guild shows the channels last seen straight away while they refresh.
- **Kept, not rebuilt.** The last eight chats are kept along with their scroll position, draft and loaded history. The last eight guilds keep their roles and member lists. Going back to a chat catches it up against its newest page. Missed messages are added, deleted ones removed and edited ones redrawn. If too much is missing to fill in, the chat starts over from the newest page. Live messages still reach kept chats, and each live event drops that channel's cached page.
- `prefetch/lookahead.rs` lists what is fetched ahead. `prefetch/remembered.rs` is the small most-recent-first store behind it.

- **Fetching ahead on launch.** When the app reopens, it restores the last text channel you had open (scoped to your instance and account, saved in `Settings::last_chat`) and warms that guild's channels and that channel's newest page in parallel with the guild list. The last direct message is saved in `Settings::last_dm` and opens when you go to direct messages. Voice channels are never auto-joined on launch.
- **Smooth scrolling.** `SmoothScroll` (`lemon-components/src/smooth_scroll/`) wraps every scrollable pane — chat timeline, channel list, member list, guild rail, profile card and mention picker — using `gpui-scroll`'s zero-dependency `ScrollPhysics` (configured with `default-features = false` so it works with `gpui-fast`). Discrete mouse-wheel ticks glide smoothly with immediate direction reversal; continuous trackpad pixel deltas stay 1:1 without double-inertia; turning `Settings::smooth_scroll` off (in Appearance settings) or enabling system reduced motion snaps immediately; and `ListState` row measurements or history prepends preserve the active glide while scrollbar drags or programmatic jumps cancel it. Stepping runs inside `window.on_next_frame` (rather than `window.request_animation_frame()` during prepaint) and `ChannelView::render` reads a cached `scrolled_up` flag rather than querying `ListState` offsets during render, so `gpui-fast` keeps its GPU-composited scroll layer active instead of bypassing it on every frame.
- **Image cache in prepaint.** `MainView` uses `div().image_cache(self.images.clone())` rather than `image_cache(...)`, because `ImageCacheElement::prepaint` doesn't push the cache onto `window.image_cache_stack`. Keeping the cache active through prepaint prevents retained views and virtualised rows (such as the guild banner on first hover) from missing `ImageLru` and blinking for a frame.

## Settings

The settings overlay (`settings/overlay/`) is built directly on `Tokens` instead of gpui-kit's generic `Settings` shell:

- **Shell.** A centered floating `SHEET_RADIUS` card on `t.raised` with `float_shadow` over a translucent scrim (no hard border), stretching to the window height (`viewport.height - 108px`, clearing the window controls) and up to `1360px` wide, split into a recessed 248px navigation rail on the left and a centered, smooth-scrolled content column (`max_w(740px)`) on the right.
- **Navigation.** Top "Back to chats" link, a live search field that filters rows across every page, quiet section headings ("App settings", "Developer"), icon + label rows with Lemon's `capsule` highlight on the active page (no trailing chevrons), and a compact user footer with an `Esc` hint.
- **Grouped cards.** Rows sit in a `CARD_RADIUS` card with inset hairline dividers, label on the left and control on the right. A card has a heading only when the page has more than one. Sliders can be reset; dropdowns and segmented controls cannot, since the default is one of their options.
- **Text.** Sentence case. A row or a page has a description only when its label does not already say it, and then one short sentence. Each control appears once. Profile is the exception: its editing form is shown locked until editing works.

## Reactions

- **Data.** `fluxer-model/src/message/reaction.rs` parses reactions on messages and the five `MESSAGE_REACTION_*` gateway events. `chat/reactions.rs` keeps each message's tally. This account's own changes go through `set_mine`, which is idempotent, so the gateway's echo of a toggle already shown changes nothing.
- **Optimistic.** `ChannelView::react` shows the change at once, sends `PUT` or `DELETE .../reactions/{emoji}/@me`, and takes the change back if the request fails. The settings remember the 27 latest picks (`emoji/picker/recents.rs`), and those lead the quick reactions.
- **Chips** (`chat/reaction_bar.rs`). Each chip is a pill raised like a capsule button. Yours is tinted with the accent and ringed. A new chip springs in with one overshoot. A rising count jellies the emoji, a falling one dips it, and the count rolls to the new number (620ms). Your own reactions spring further, burst eight sparks and a ring, and sweep the accent tint in; taking yours back sweeps it out. A chip that drops to nothing stays in the tally's `leaving` list for 320ms, fading and shrinking while its place closes up. The clock is the chip's `Bump`, so a row that scrolls back into view after the pop shows it settled.
- **Hover bar** (`chat/hover_toolbar.rs`). It floats raised over a hovered sent message's top right corner and rises 16px into the row above. It holds three quick reactions and the picker. Its corners follow the roundness setting. Because it leaves the row's bounds, the row and the bar share one hover state (`share_hover`), and the bar occludes the row beneath it. The context menu leads with four quick reactions and "Add reaction".
- **Picker** (`emoji/picker/`). The overlay has a search field (Enter picks the first match), a skin-tone button that cycles and is saved, a category rail, a virtualised grid of sections that starts with "Frequently used", and a footer that names the hovered emoji and its shortcode.

## Left out

The exploratory prototype had features the client has no data for yet:

- a command palette (Ctrl+K);
- unread and mention badges, and channel topics;
- a typing indicator;
- code blocks with a language label and copy button (the markup parser has no code spans);
- names coloured by role (messages don't carry the author's roles).

None of these were ported, because a control with nothing behind it is worse than none. Add each one along with its data, using the prototype's look.
