# Migration plan

Lemon stays usable after every milestone. Each milestone ends with a commit. Before that commit, these must pass:

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --workspace --locked
cargo test --workspace --doc --locked
```

Each milestone also gets a benchmark comparison in [benchmarks.md](benchmarks.md) and an entry in [changes.md](changes.md).

A risky refactor gets characterization tests before it lands. A bug fix gets a failing regression test before the fix.

## D0: audit and baseline (done)

- [current.md](current.md) records each finding with file and line references.
- [benchmarks.md](benchmarks.md) holds the baseline numbers.
- [target.md](target.md) and [ADR 0001](decisions/0001-workspace-layout.md) fix the layout.

## D1: workspace foundation (done)

- The root `Cargo.toml` is now both the workspace and the `lemon` package. `members = ["crates/*"]` arrives with the first crate in D2, because Cargo rejects a glob that matches nothing.
- Every dependency version lives in `[workspace.dependencies]`, together with `default-features = false` where the old manifest had it. Each crate names its own features, so a future `fluxer-model` does not inherit tokio's runtime features.
- `[workspace.lints]` denies `unsafe_op_in_unsafe_fn` and warns on `dbg!`, `todo!`, `unimplemented!` and `unsafe` without a `SAFETY` note. None of them fire today.
- CI runs clippy and nextest with `--workspace`. `cargo test --doc` starts in D2, since a crate with only a binary has no doc tests to run. The flake only defines a dev shell, so it needs no change.
- Bench scripts work without edits, because the binary is still `lemon` at the root.
- Verification: `cargo tree -e features,normal,build,dev` prints the same 3 501 lines before and after, so every crate builds with the same features and the binary is unchanged. fmt, clippy `-D warnings` and nextest (571 passed, 38 skipped) all pass.

## D2: protocol models → `fluxer-model`

1. Characterize the wire format first. Add round-trip tests over sanitized JSON fixtures for READY, MESSAGE_CREATE, GUILD_CREATE, channel overwrites and voice states. Done for messages, guilds, roles, channel overwrites and voice states in `crates/fluxer-model/tests/wire.rs`. READY stays in the gateway, so its fixture moves with `fluxer-client` in D4.
2. Move `api/models.rs` and its sibling wire types (`members`, `profile`, `reaction`, `social`, `embed`, `limits`) into `crates/fluxer-model`. The upload types that read Unix `Metadata` stay in the client. Done.
3. Change the IDs to `Copy` `u64` newtypes, serialized as decimal strings, and migrate all call sites in one wave. No string-ID shim survives the milestone. Done; see [decision 0002](decisions/0002-snowflake-ids-and-permissions.md) for `u64` over `NonZeroU64`.
4. Turn permissions into `Permissions` bitflags. Overwrites become `OverwriteTarget`. Done. Parsing `Permissions` is strict, but `Guild` and `GuildRole` fields read an odd value as empty, as before, so one field cannot drop a guild list.
5. Add proptest: an ID round-trips through its string form, sorting by ID matches sorting by timestamp, and permission bits round-trip. Done in `id.rs` and `permissions.rs`.

## D3: runtime and cancellation

1. Write a regression test first. It drops the GPUI task returned by `spawn_request` and asserts that the Tokio future is dropped too. It fails today. Done.
2. Hold the Tokio side in an `AbortOnDropHandle` (`tokio-util` is already a dependency). Done. Requests the server must see through use `spawn_mutation`, which keeps running after the view drops it. `GuildRoles::load` had the same leak and got the same fix.
3. Replace the `MemCache` scan with an O(1) LRU. The entries go in an ordered map keyed by tick, with a key → tick index beside it, so the oldest entry is always the first one. Add a test that checks eviction order and the budget. Done with `hashlink::LinkedHashMap` instead, since an ordered map by tick would add a B-tree update to every hit. `hashlink` was already in the lockfile through sqlx.
4. Split `runtime.rs` into the executor, the GPUI bridge, and the image client plus its memory cache. Done as two modules, not three. `runtime.rs` keeps the executor and the bridge, about 70 lines that change together. `image_client.rs` holds the image client and its memory cache.
5. Make the gateway take a `tokio::runtime::Handle` instead of reading `RUNTIME`. That removes the `api → runtime` cycle. Done. The api tests build their own runtime.

## D4: headless client → `fluxer-client`

1. Move `api/client.rs` and `api/gateway.rs` into `crates/fluxer-client`. Move the gateway benchmark's SQLite and voice parts to the crates that own them. Done. The gateway also split into handle, connection, inbound, outbound and wanted modules.
2. Make the event and command channels bounded, and coalesce Focus and member subscriptions. Done. Events use a channel of 256 with backpressure on the socket. Commands became a `watch` of the wanted state, so focus, member lists, voice joins and flags, and member searches all coalesce.
3. Add a batching consumer in `main_view`. It drains every event that is ready and applies them in one `update`. Measured and not done: GPUI overhead is about 0.13 µs per update, and frames are not affected. D5 revisits it with renders per event in the real views.
4. Write tests against a local `tokio-tungstenite` server with paused time. They cover hello and heartbeat, missed heartbeat acks, resume with seq, reconnect backoff, fatal and session close codes, malformed dispatches, duplicate events, and backpressure when the consumer stalls. Done, over an in-memory duplex instead of loopback TCP, which made paused time flaky. Duplicate events are left to D5: the gateway forwards what the server sends, and the reducers decide what a duplicate means. The READY fixture deferred from D2 is in `crates/fluxer-client/tests/fixtures/`.

## D5: application state → `lemon-state`

1. Inventory the state held in `components/` entities: messages, channels, members, presence, voice states and read state. Done, in [current.md](current.md). Lemon keeps no read state.
2. Pull the gateway-event reducers out of `MainView::apply_live` into GPUI-free state types. Views keep render-only fields. Done for messages (`MessageLog`) and for friends and presence (`Friends`). The member directory and voice members answer with view types, so they move with the D7 view split. The channel list mixes its data with fold and selection state and has no tests, so it gets both in D7.
3. Write proptests for message reconciliation: ordering, duplicates, edits and deletes in any order, and confirming an optimistic send by nonce. Done. The proptest found six bugs, each now pinned by a regression test ([changes](changes.md)).
4. Measure channel switching and the number of renders per event before and after. Partly done. `cargo benchmark run timeline` measures the timeline under live traffic before and after. D5 did not change invalidation, so renders per event and channel switching frame times move to D7 ([benchmarks](benchmarks.md)).

## D6: persistence and assets → `lemon-storage`

1. Move `store.rs`, the migrations and `disk_cache.rs`. `Store` takes and returns settings as `serde_json::Value`, or generically, so storage stops depending on the settings types. Done, generically: `settings::<T>()` and `save_settings(&impl Serialize)`. The store tests run against SQLite files in a tempdir, including a database migrated from before the settings table existed. The full `Settings` round trip and the benchmark that saves it stay in the binary beside the type.
2. Secure credentials. Write a migration test first: a database with a plaintext token gets its token moved to the keyring and the column cleared, and the user stays signed in. Then add an `oo7` backend with a logged fallback for systems without a Secret Service. Deferred by the user: the token stays in SQLite as it is.
3. Fix the disk cache accounting so an overwrite subtracts the old file's size. Write the regression test first. Move eviction off the calling thread. The fix is done, and its test failed before it. Eviction stays where it is: its only caller, the image client, already runs `put` on Tokio's blocking pool without awaiting it, so a scan never holds up the UI or a response. The cache's opening scan now runs on a thread of its own instead of the app runtime, so the crate needs no executor.

## D7: UI, components, theme

1. `design/` → `lemon-theme`. Break the `settings → components` cycle by moving the sidebar width bounds into settings or theme. Done. The bounds are tokens in `lemon-theme`, and the fonts moved with it. The Open VSX search went to the settings overlay instead, so the theme crate does no network.
2. Move the reusable widgets with no app imports into `lemon-components`. Feature views go to `lemon-ui` as vertical slices. Done for `lemon-components`: 17 modules, emoji and markup among them, about 9 600 lines. Four widgets reached into the app first, and each now takes what it needs. Smooth scroll takes its on or off switch as a GPUI global that settings sets. The animated image decodes on a thread of its own instead of the app runtime. The avatar takes an image source, and the binary converts Fluxer's image URLs. Emoji text takes a function that builds a custom emoji URL instead of the Fluxer media client. `lemon-ui` was not created, with the evidence in [target.md](target.md). The D5 leftovers split the same way. The direct message list moved to `lemon_state::DirectMessages` with tests. The member directory and voice members still answer with view types, so they stay in the binary.
3. Compare the window bench and the incremental rebuild of a UI file against the baseline. Done ([benchmarks](benchmarks.md)). An edit in a theme or widget file rebuilds in about half the time, an edit in a view rebuilds as before, and the runtime benches did not move beyond noise.

## D8: media and platform

1. Move `voice/` into `lemon-voice`, minus its six GPUI files, which stay in `lemon-ui`. Done, with the GPUI files staying in the binary. Voice stopped reading the global runtime first, and it now runs on whatever runtime its caller is in. A room whose last handle is dropped now leaves the call, which only `close()` did before.
2. Move `video_surface/`, the capture code and the GStreamer pipeline into `lemon-video`. Move the portals, PipeWire and clipboard into `lemon-platform`. Done for `lemon-video`: capture, codecs and frame conversion. `video_surface/` draws with GPUI, so it stays in the binary. `lemon-platform` was not created. The portal code is 105 lines that only capture uses, PipeWire audio is part of voice, and the clipboard is used by views. The crate would have held three unrelated pieces with one caller each.
3. Replace the 10 s real-time wait in `room::tests` with paused time. Done another way: the test shortens the ack timeout to 1 s. The str0m peers read the system clock, so under paused time their timer loop would spin.
4. Group each crate and the binary by feature, which the user asked for during D8. Done, with a workspace lint that keeps the folder style.
5. Compare rebuilds and the media benches against D7. Done ([benchmarks](benchmarks.md)). A body edit in media code rebuilds in 31 to 47 % less time. Pixel conversion runs slower in the new binary with unchanged source, by at most 0.17 ms per 1440p frame.
6. Audit renders and review the repo for bugs. Done ([changes](changes.md)). Two render fan-outs and seven bugs were fixed. The review also found a live test that had failed unseen since D5, because it was ignored. The app was right and the test was out of date. It now runs with the others.

## D9: consolidation

1. Merge any crate that turned out too thin. Delete leftover shims. Done. No crate was merged, for the reasons in [target.md](target.md). Unused dependencies and dead Opus code were deleted.
2. Run the full benchmark suite and finish [benchmarks.md](benchmarks.md) and [changes.md](changes.md). Done. Runtime speed held apart from pixel conversion, and real edits rebuild in roughly half the time.
3. Review the app for bugs and slow paths, which the user asked for. Done ([changes](changes.md)). Channels, servers, roles and bulk deletes now follow the gateway live, and CPU screen capture reuses its buffers.
4. Shared controls and a Design system page, which the user asked for. Done ([changes](changes.md)).
5. One last benchmark check right before the pull request. Pending. It should cover the new screen capture path.

## Progress

| Milestone | Status | Commit |
| --- | --- | --- |
| D0 | done | `docs: D0 audit and baselines` |
| D1 | done | `build: D1 workspace foundation` |
| D2 | done | `refactor: move wire models into fluxer-model`, `refactor: snowflake ids and permission bitflags` |
| D3 | done | `fix: cancel superseded requests`, `perf: O(1) eviction in the image memory cache`, `refactor: move the image client out of runtime.rs`, `refactor: the gateway runs on a runtime handle`, `fix: cancel the remaining superseded Tokio reads` |
| D4 | done | `refactor: move the API and gateway client into crates/fluxer-client`, `refactor: split the gateway into handle, connection, inbound and outbound modules`, `test: characterize the gateway connection against an in-memory server`, `fix: the gateway bounds its events and collapses stale commands`, `test: a sanitized READY snapshot reaches the app and its session resumes` |
| D5 | done | `refactor: message order and send identity move to lemon-state`, `fix: messages keep id order, deletes win and edits never go back`, `bench: the timeline under live traffic, and prepend in scrollback order`, `refactor: the friends list and presence move to lemon-state` |
| D6 | done, without credentials | `fix: a rewritten disk cache entry no longer counts twice`, `refactor: the store, migrations and disk cache move to lemon-storage`, `bench: time disk cache puts and rewrites in the startup bench` |
| D7 | done, `lemon-ui` not created | `refactor: design tokens, controls and fonts move to lemon-theme`, `refactor: reusable widgets, emoji and markup move to lemon-components`, `refactor: the direct message list moves to lemon-state` |
| D8 | done, `lemon-platform` not created | `refactor: screen capture and video coding move into lemon-video`, `refactor: voice connections move into lemon-voice`, `fix: a room dropped without closing it still leaves the call`, `refactor: the binary groups its views into feature slices`, `fix: talking muted redraws only the mute button`, `fix: a gateway that never says hello is tried again` and the six commits after it |
| D9 | done, except the last check before the pull request | `build: remove dependencies nothing uses`, `refactor: remove dead code from the Opus wrapper`, `fix: a server's channels follow its changes while it is open`, `perf: screen frames converted on the CPU reuse their memory`, `perf: screen frames that keep their size are converted by the yuv crate`, `fix: servers joined, renamed or left elsewhere show in the rail at once`, `fix: role changes, role assignments and bulk deletes arrive live`, `fix: quick clicks on a reaction reach the server in order`, `refactor: one shared component library for every control in the app`, `style: seven text sizes instead of seventeen`, `fix: glass colors layer properly, so hover, danger and spoilers show as meant`, `feat: a Design system page in settings shows every shared control live` |
