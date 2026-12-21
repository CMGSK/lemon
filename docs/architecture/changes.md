# Fixes and improvements from the workspace rewrite

This file lists every bug fixed and every measured improvement that came out of the refactor. Each entry has its milestone, a regression test or measurement, and a commit. A known issue that is not fixed yet lives in [current.md](current.md).

## Bug fixes

| Milestone | Fix | Evidence |
| --- | --- | --- |
| D3 | Dropping the task from `spawn_request` used to leave its Tokio request running. A search replaced on every keystroke, a jump to an older message, a server probe or a view that closed mid-load kept its HTTP request going until it finished, and the result was then thrown away. Reads now stop when their task is dropped. Changes the server must see through (closing a DM, friend actions, emoji upload, rename and delete, reactions) moved to `spawn_mutation`, which keeps the old run-to-completion behaviour on purpose. The same leak sat in GPUI tasks that awaited a bare `RUNTIME.spawn`: a guild role fetch replaced by a gateway snapshot, the Open VSX theme search and download, the stream preview poll, the channel fetch after a voice move and the instance limits refresh. They now await `spawn_cancellable`. Saving an image to disk and sending a message still finish on purpose. | `runtime::tests::dropping_a_request_task_cancels_the_request` fails before the fix, `a_mutation_finishes_after_its_task_is_dropped` guards the mutation path |
| D4 | The gateway queued parsed events without limit. While the UI was busy, a READY or a burst of messages and presences grew memory with no bound. Events now go through a channel of 256. When it fills, the connection holds what the current frame produced and stops reading the socket, so TCP pushes back on the server. Heartbeats keep going, and a missing ack while reading was paused no longer drops the connection. Commit `5a0cf6d`. | `gateway::tests::a_stalled_consumer_stays_connected_and_loses_nothing` stalls the app for 30 heartbeats over 2 000 messages. It failed before the fix: the server wrote every frame. Now the server stays blocked, the connection survives, and all 2 000 arrive in order. |
| D4 | Gateway commands made while the gateway reconnected were queued and all replayed once the session started. Three quick guild switches focused each guild in turn. A voice rejoin sent the old join and its leave. Each mute toggle and each keystroke of a member search went out in turn, and the answers to stale searches were thrown away. The handle now records what the app wants, and the connection sends only the difference from what it last sent. Commit `5a0cf6d`. | `gateway::tests::commands_made_while_waiting_collapse_into_the_latest` failed before the fix (the first frame focused guild 1). Now one focus, one join with the latest mute state once the voice server answers, and one search go out. |
| D4 | The gateway benchmark panicked on its first parse after D2, because its fixtures still used ids like `"u_me"`, so no gateway number could be measured. Commit `6a9014b`. | `gateway::inbound::bench::benchmark_fixtures_parse_completely` runs in the normal suite |
| D4 | `bench/gateway_webrtc.sh` let libtest run the filtered benchmarks in parallel, so they competed for cores. Commit `1ba5713`. | `sqlite_50_ms` read 2.147 ms in parallel and 1.712 ms serially (medians of 5) |

## Improvements

| Milestone | Change | Before | After |
| --- | --- | --- | --- |
| D3 | The image memory cache evicts its least recently used item in O(1) instead of scanning every entry under its lock. `hashlink` was already in the build through sqlx. | 3.012 µs per put with 4 096 small items resident, 32.9 ns per hit | 0.068 µs per put, 17.6 ns per hit ([benchmarks](benchmarks.md)) |

## Structure

| Milestone | Change | Why |
| --- | --- | --- |
| D4 | The HTTP and gateway client moved to `crates/fluxer-client`. It exports only its own items, and models come from `fluxer-model` directly. | The client builds and tests without GPUI or media. |
| D4 | `gateway.rs` (1 371 lines) split into the handle, the connection, inbound parsing, outbound payloads and the wanted state. | Each module does one job. The connection loop can be read without the payload shapes. |
| D4 | The gateway connection is tested against an in-memory WebSocket server with paused Tokio time: identify, heartbeats, missed acks, resume, backoff, close codes, invalid sessions, malformed events, backpressure, coalescing and a sanitized READY. | Real loopback TCP made paused time flaky, since Tokio advanced the clock while bytes were in flight. With an in-memory duplex, 13 tests pass 10 runs out of 10 in about 30 ms. |
