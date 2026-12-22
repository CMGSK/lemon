# Current architecture (D0 audit)

Audited at `5a17566` on 2026-12-21. Line references point at that commit.

## Shape

Lemon is one binary crate, `lemon`, of about 91k lines of Rust.

| Module | Lines | Job |
| --- | ---: | --- |
| `components/` | 45 331 | GPUI views, and most of the application state they own |
| `voice/` | 25 029 | LiveKit signalling, str0m WebRTC, Opus, denoise, capture, encode, decode |
| `api/` | 4 794 | REST client, gateway, wire models |
| `design/` | 3 816 | tokens, theme import |
| `markup/` | 3 334 | message markdown parsing and layout |
| `media_player/` | 2 039 | inline and full-screen video via GStreamer |
| `emoji/` | 1 167 | emoji tables and lookup |
| `video_surface/` | 1 132 | Linux wgpu/dmabuf video surface |
| rest | ~3 900 | `runtime`, `store`, `settings`, `disk_cache`, `image_lru`, `auth`, `app`, `fonts`, `prefetch`, ... |

The largest files are `components/chat/channel_view.rs` (1 801), `components/chat/timeline.rs` (1 790), `components/main_view.rs` (1 666), `components/chat/composer.rs` (1 407) and `api/gateway.rs` (1 404).

## Module dependencies

The edges come from `crate::` paths. Test-only edges are marked.

```
api            -> runtime                       (+ settings, store, voice in tests)
runtime        -> api, disk_cache
disk_cache     -> runtime                       (+ emoji, fonts in tests)
voice          -> api, runtime, settings
settings       -> components, design, voice
store          -> design, link_rewrite, settings, voice
markup         -> api, components, design, image_lru, voice
media_player   -> components, fonts, markup, runtime, settings
components     -> nearly everything
emoji, image_lru, remembered -> nothing
```

Two cycles block a straight crate split:

- `api -> runtime -> api`. `api/gateway.rs:156` spawns on the global `runtime::RUNTIME`. `runtime` only needs `api::Result` and `api::Error` for `spawn_request`.
- `settings -> components -> settings`. `settings.rs:60` and `settings.rs:255` reference `components::sidebar_resize` for a width constant and its clamp. Resolved in D7: the bounds are tokens in `lemon-theme`, which both read.

`api` has no GPUI import. That makes it the cheapest first extraction.

Of the 89 files in `voice/`, six import GPUI: `call.rs`, `nv12_frame.rs`, `switches.rs`, `self_view.rs`, `stream_previews.rs` and `muted_voice.rs`. The rest is media logic that can be tested headless.

## Findings

Each finding was checked against the code. The ✔ mark means the preliminary report was confirmed.

### Runtime (`src/runtime.rs`)

- ✔ **Cancellation leak.** `spawn_request` (`runtime.rs:29-45`) runs the future on Tokio and awaits the `JoinHandle` inside a GPUI task. Dropping the GPUI `Task` drops the `JoinHandle`, and that detaches the Tokio task instead of aborting it. A superseded request still runs to completion and holds its sockets and memory. There are 29 call sites. `ImageClient` already uses `AbortOnDropHandle` (`runtime.rs:104-201`), so it is not affected. Resolved in D3: reads cancel on drop, and requests the server must see through use `spawn_mutation`. `GuildRoles::load` (`guild_roles.rs`) had the same leak and is fixed too.
- ✔ **O(n) LRU eviction under a mutex.** For every entry it evicts, `MemCache::put` (`runtime.rs:67-100`) scans the whole `HashMap` with `min_by_key`, and does so while holding the lock. The budget is 4 MiB and items are capped at 64 KiB, so the map holds a few hundred entries at most. The cost is bounded, but it lands on the image fetch path. Resolved in D3: eviction pops the front of a linked hash map. A put with 4 096 entries resident went from 3.0 µs to 0.07 µs.
- ✔ **Mixed responsibilities.** One file holds the global executor, the GPUI request bridge, the memory cache and the GPUI `HttpClient` implementation.
- ✔ - A global `LazyLock` runtime (`runtime.rs:18-25`) is reached from library code (`api/gateway.rs:156`), so nothing can run the client on a test runtime or with paused time. Resolved in D3: `Gateway::connect` takes a `Handle`, and nothing under `api/` reads `crate::runtime`.

### Gateway (`src/api/gateway.rs`)

- ✔ **Unbounded queues.** Events and commands both use `futures::channel::mpsc::unbounded` (`gateway.rs:142-143`). If the UI stalls, events pile up without limit. Resolved in D4: events go through a channel of 256 with backpressure on the socket, and commands collapse into the latest wanted state.
- **No batching on the consumer.** `main_view.rs:313-323` takes events one at a time and runs a full `this.update(...)` for each, so every event can notify and re-render. A READY or a burst of presence updates becomes hundreds of separate entity updates. Measured in D4 with a proxy and not changed: an update costs about 0.13 µs of GPUI overhead, and GPUI redraws once per frame however many updates notified. See [benchmarks](benchmarks.md).
- Reconnects use backoff from 1 to 30 s. Fatal and session close codes are classified (`FATAL_CLOSES`, `SESSION_CLOSES`). Resume uses `seq`. Malformed dispatches are logged with `eprintln!` and skipped. None of this has a headless test against a local WebSocket server. Resolved in D4: 13 tests drive the connection against an in-memory WebSocket server with paused time.

### Models (`src/api/models.rs`)

- ✔ **String IDs.** `GuildId`, `ChannelId`, `UserId` and `MessageId` wrap `String` (`models.rs:17,31,64,84`). Every copy allocates, every hash walks the bytes, and ordering is lexical, not chronological. Snowflakes are `u64` on the wire as decimal strings. There are about 430 uses and 146 `.as_str()` calls across `src/`. Resolved in D2. No call site depended on the lexical order.
- ✔ **Permissions as strings.** `Guild.permissions: Option<String>`. `parse_permissions` (`models.rs:136`) returns `None` on bad input, and `PermissionOverwrite::allow_bits`/`deny_bits` (`models.rs:153-158`) turn that into `0`. A malformed overwrite is silently treated as "no change". The overwrite `kind` is a bare `u8`. Resolved in D2; see [decision 0002](decisions/0002-snowflake-ids-and-permissions.md).
- ✔ **Numeric discriminators.** `ChannelKind` and `MessageKind` use `From<u16>` with an `Other(u16)` fallback (`models.rs:176,293`). That is reasonable for forward compatibility, and it stays.
- ✔ **Filesystem coupling.** `AttachmentUpload`/`AttachmentSource::File(PathBuf, AttachmentFileMetadata)` (`models.rs:457-518`) reads Unix `Metadata` (dev, ino, mtime, ctime) inside the wire model module. It is used only by `api/client.rs`. Resolved in D2: the upload types stay in the binary.

### Storage (`src/store.rs`, `src/auth.rs`)

- ✔ **Plaintext token.** `session(instance, token)` holds the bearer token in clear text in `~/.config/lemon/lemon.db` (`store.rs:35`, `migrations/20261202120000_session.sql`). The directory mode is 0700, but backups, sync tools and other processes running as the same user can still read it. Unchanged in D6: the user deferred moving it to a keyring.
- ✔ **Coupling.** `Store` owns session, settings and the schema. Its tests import design tokens, link rewriting, settings and voice types. `store.rs:73` carries `// TODO handle multiple ID's`. Resolved in D6: `Store` lives in `crates/lemon-storage`, takes settings as any serde type, and its tests use their own types.
- Settings are one JSON blob with a `json_valid` check. That is fine and stays.

### Disk cache (`src/disk_cache.rs`)

- **Overwrite accounting drift (bug).** `put` (`disk_cache.rs:107-129`) adds `bytes.len()` to `used` even when the key already exists and its file is replaced. `used` then runs ahead of the real size, and an eviction scan of the whole directory starts early. `evict` resets `used` to the real total, so the drift heals itself. The cost is extra full-directory scans, and, as D6 found, lost files: once the real size sits between 90 % of the budget and the budget, the early scan deletes images to reach 90 %. Fixed in D6.
- Eviction runs a synchronous `read_dir` and sort on whichever thread hits the budget. Checked in D6: the only caller, the image client, runs `put` on Tokio's blocking pool and does not await it, so the scan never blocks the UI or a response. It stays.
- The cache is capped at 1 GiB with no user setting.

### Image LRU (`src/image_lru.rs`)

- Has an 8 MiB budget, a 6 MiB sub-budget for animated images, and a cap of 4 in-flight loads. It calls `malloc_trim` after 16 MiB of evictions, at most once every 2 s. It is self-contained and has no crate dependencies.

### Build

- A clean dev build takes 3m28s wall and 44m29s CPU on 16 cores. Most of that is dependencies: `[profile.dev.package."*"] opt-level = 3`.
- An edit anywhere recompiles the whole 91k-line crate. Appending a `const` costs about 3.3 s. A real change to a function body in `api/models.rs` costs 8.9 s.
- The debug binary is 1.79 GB.

### Tests

- There are 571 tests: 550 `#[test]` and 22 GPUI tests. Another 38 are `#[ignore]` (benchmarks, live and hardware). Under nextest the suite takes 11.2 s.
- One test dominates the time. `voice::rtc::room::tests::missing_track_ack_keeps_subscriptions_and_allows_microphone_retry` takes 10.1 s because it waits on real time. It should use paused Tokio time.
- The `store` and `api::gateway` tests reach into `settings`, `voice` and `design`. That is test-only coupling, and it has to go before those modules can move into their own crates. The `store` part is gone in D6.

## Application state (D5 inventory)

Taken at `c548359`. `MainView::apply_live` (`components/main_view.rs`) hands each gateway event to the entity that owns its state. Before D5 every reducer below was a GPUI entity or lived inside one.

| State | Where | Tests | D5 outcome |
| --- | --- | ---: | --- |
| messages: order, identity, pending sends, deletes | `chat/timeline.rs` | timeline unit tests | moved to `lemon_state::MessageLog`. The timeline keeps the rows it draws. |
| friends, requests, presence | `friends/store.rs` | 0 | moved to `lemon_state::Friends`. The entity keeps the requests, the notice and the toasts. |
| sends queued per channel | `chat/send_queue.rs` | GPUI scenario test | stays. It owns HTTP requests and their retries. Its nonce comes from `lemon-state`. |
| guild members and mention search | `member_directory.rs` | 4 | stays for now. It answers with `MentionTarget`, a view type holding `SharedString` and avatar sources, and its tests already run without a window. Moving it means splitting the search from that projection, which belongs with the D7 view split. |
| voice states per channel | `components/voice_members.rs` | 3 | stays for now, for the same reason: it stores `Author`, a view type. |
| guild channels | `channel_list/mod.rs` | bench only | stays. `GuildView` is view state mixed with fold, selection and glide state. |
| direct messages | `channel_list/mod.rs` | 0 | moved in D7 to `lemon_state::DirectMessages`, with 9 tests. The channel list keeps the selection and the close requests in flight. |
| roles | `guild_roles.rs` | 3 | stays. It is a request plus a pure permission calculation. |
| reactions | `chat/reactions.rs` | 6 | stays. It is pure already, but carries animation timing (`Instant`), which is view state. |
| read state | none | — | Lemon tracks no unread or read markers. |

A delete still shifts the rows behind it in the log. 500 deletes in a 5 000 message channel take 4.3 ms ([benchmarks](benchmarks.md)), about 9 µs each, so it stays.

The gateway echo of our own message can settle a send before the HTTP answer does. `ChannelView` used to leave that row's motion keyed by the nonce, so it lost its animation. `settle_row` now moves the motion over in both cases (test `a_sent_message_slides_the_chat_up_and_the_echo_does_not_cut_it_short`).

## Invalidation (D7 audit)

`MainView::apply_live` hands each gateway event to the one entity that owns it, and every receiver checks whether anything it draws changed before it calls `notify`:

- `Friends` re-renders on a presence only when the presence changed.
- `MemberDirectory` re-renders after a member chunk only when a member changed.
- `ChannelView` returns early for events in other channels.
- The channel list re-renders for DM activity and presence only while Home is showing, and for voice only when the event touches the open guild.

The channel list bench counts renders: 60 voice joins in another guild cause 0 renders, and 60 speaking changes in the open guild cause 60 ([benchmarks](benchmarks.md)). The other views have no render counter, so their counts are read from the code, not measured. Cloning in `components/` was not audited beyond the duplicate D5 removed.

## Left open by the audit

The audit left two areas for later milestones:

- Settled in D8: cleanup in `lemon-voice`. Dropping a room now leaves the call. The other detached tasks end with their owner, or finish a bounded leave or delete on purpose.
- Settled in D9: CPU screen capture allocated a fresh output buffer per frame. It now reuses them ([changes](changes.md)). Copies in the clip player were not audited.

Known and not fixed: `GUILD_MEMBER_REMOVE` is not handled, so someone who left a server can still be suggested in mentions until a restart.

The keyboard does not reach the rows of the channel, direct message, member and server lists, emoji tiles or reactions yet. They need arrow keys rather than one Tab stop per row.
