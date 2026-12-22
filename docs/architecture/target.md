# Target architecture

Lemon becomes a Cargo workspace. The root package stays the `lemon` binary, and it is the composition root. Library crates live under `crates/`. The layout is recorded in [ADR 0001](decisions/0001-workspace-layout.md).

A crate exists only when it earns its place in one of two ways:

- it enforces a boundary that keeps GPUI, I/O or media out of code that must not depend on them, or
- it measurably cuts rebuild time.

The table shows the layout after D9. `cargo tree` on each crate confirmed the last two columns. [migration.md](migration.md) records how each row came about.

| Crate | Owns | May depend on | Must not depend on |
| --- | --- | --- | --- |
| `fluxer-model` | snowflake IDs, permission bitflags, wire types, serde | serde, jiff, bitflags | tokio, reqwest, std::fs, GPUI |
| `fluxer-client` | REST client, gateway session, reconnect, a bounded event queue, the wanted state | `fluxer-model`, tokio, reqwest, tokio-tungstenite | GPUI, SQLite, media |
| `lemon-storage` | SQLite schema and migrations, the session, the settings blob, the disk cache | sqlx, serde, sha2, dirs | GPUI, `fluxer-client` |
| `lemon-state` | application state and the reducers that apply gateway events and REST results: message order and identity, the friends list and presence, the direct message list | `fluxer-model`, jiff | GPUI, tokio, I/O |
| `lemon-voice` | LiveKit signalling, WebRTC, Opus, denoise, mixing, PipeWire audio, sharing and watching streams | `fluxer-model`, `fluxer-client` for the session and the voice server, `lemon-video`, str0m, ort, pipewire | GPUI, chat state |
| `lemon-video` | capture and its screencast portal, encode, decode, frame conversion | `fluxer-model` for the share limits, GStreamer, ashpd, pipewire, str0m for its `Codec` type only | GPUI, chat state, network |
| `lemon-theme` | design tokens, text and control sizes, layout bounds, surfaces, motion, fonts, theme import from local files | GPUI | state, network. The Open VSX theme search is HTTP, so it stays in the binary. |
| `lemon-components` | every shared control (buttons, fields, choices, dialogs, cards) and reusable widgets with no app knowledge: avatars, emoji, markup, smooth scroll, image fit, modal overlay, pane header | GPUI, `lemon-theme` | state, `fluxer-client`. Images load through GPUI's own HTTP client. |
| `lemon` (root) | `main`, the Tokio runtime, the GPUI request bridge, asset wiring | everything | — |
| `lemon-bench` (`bench/`) | building, running and comparing benchmarks, and what they share. Other crates use it only as a dev-dependency | serde_json, sha2 | anything in the app |

Dependencies point down the table. Nothing below `lemon-theme` sees GPUI.

## Changes from the brief, with reasons

- **No `lemon-runtime` crate.** After the cancellation fix the runtime is a `LazyLock<Runtime>` plus one GPUI bridge function. A crate for that adds a boundary and no enforcement. Library crates take a `tokio::runtime::Handle`, or run on whatever runtime the caller is in. The executor and the bridge stay in the binary.
- **`lemon-assets` folds into `lemon-storage` and the binary.** The disk cache is storage. The image client and `image_lru` are GPUI cache adapters, so they belong with the presentation code. Embedded assets (`assets::AllAssets`) already come from `gpui-kit`.
- **No `lemon-platform` crate.** The portal code is 105 lines that only screen capture uses, PipeWire audio is part of voice, and the clipboard is used by views. Each lives with its one user.
- **`lemon-storage` and `lemon-state` stay separate.** They are the two smallest crates, at 446 and 747 lines without tests, so D9 looked at merging them. `lemon-storage` needs sqlx and Tokio, 107 packages in all. `lemon-state` needs neither and builds with 16. Merged with each other or with the client, the state tests would compile a database or a network stack, and nothing would stop a reducer from doing I/O. Folded into the binary, both would need GPUI to test.
- **`lemon-ui` is not created.** At D7 the feature views still imported the binary: of the 158 view files, 24 used `voice`, 31 used `settings` and 14 used the `runtime` request bridge, which stays in the binary. Two binary modules, `member_directory` and `lookahead`, import the views back. A crate holding the views would also hold nearly all of the binary, and moving 9 600 lines out in D7 did not change the rebuild after a view edit ([benchmarks](benchmarks.md)). Voice became a crate in D8, which leaves settings, the bridge and the two modules that import views. The binary's folders are vertical slices already, so the crate would add a boundary without a rebuild gain.
- **No `lemon-test-support` yet.** The shared fixtures are sanitized gateway JSON files. They live under `crates/fluxer-client/tests/fixtures/` and are read with `include_str!`. The crate gets added if a second crate needs the same builders.

## Rules that apply to every crate

- Dependencies, profiles and lints are declared once in the root `[workspace.*]` tables. Crates opt in with `workspace = true`.
- Public APIs stay minimal. Use `pub(crate)` unless another crate needs the item.
- No traits with a single implementation, no dependency-injection containers, and no `utils` crate.
- A library crate never reads a global executor. Each crate has headless tests under `tests/`. These run against real SQLite in a tempdir, local HTTP and WebSocket servers, and paused Tokio time.
- Files are grouped by feature, one folder each. In the binary these are vertical slices such as `chat/`, `channel_list/`, `call/` and `settings/`. Each owns its view and its view-model glue.

## Data shapes

- **IDs.** IDs are `struct ChannelId(u64)`. They are `Copy`, `Ord` by creation time, and serialize as decimal strings on the wire. They do not convert into each other. [Decision 0002](decisions/0002-snowflake-ids-and-permissions.md) explains why they wrap `u64` and not `NonZeroU64`.
- **Permissions.** `Permissions` is a `bitflags` `u64`. A string that fails to parse is a deserialization error. Fields whose failure would discard a whole guild read as empty instead, as the old code did. Overwrites become `enum OverwriteTarget { Role(RoleId), Member(UserId) }`.
- **Gateway queues.** Events flow through a bounded channel of 256. When it is full the connection stops reading the socket, so the size only sets how far parsing runs ahead of the app, and it was not tuned. The consumer applies one event per `update`. Batching was measured in D4 and saved too little to keep (see [benchmarks](benchmarks.md)). Commands are not queued. The handle writes what the app wants (focus, member list, voice and its flags, the latest member search) into a `watch` channel, and the connection sends the difference from what it last sent, so only the latest of each counts.
- **Credentials (deferred).** The user deferred this after D5, and the token stays in SQLite as it is. The plan, kept for when it is picked up: the session token goes to the Secret Service through `oo7`, keyed by instance. SQLite keeps only the instance URL. On the first start after the upgrade, a migration moves an existing plaintext token into the keyring and clears the column. If no Secret Service is reachable, the token stays in SQLite and a warning is logged. That way the user can still sign in.
- **Controls come from `lemon-components`.** A view picks a component and one of its variants, and takes text sizes from `TextSize` and heights from `ControlSize`. The Design system page in settings shows them all. The exceptions are deliberate: the message body at 14.5 px and the sizes tied to its layout, the composer, the context menu, controls drawn over media, and the grouped rows and code boxes on the login screen.
