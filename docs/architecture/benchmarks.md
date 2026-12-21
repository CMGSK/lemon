# Benchmarks

Every figure here is measured. Each milestone that can move a number reruns the matching suites and adds a column, or a row for build figures. Raw runs live under [`benchmarks/`](benchmarks/), one directory per milestone. `bench/compare.sh before.jsonl after.jsonl` prints medians and their deltas.

## Machine and method

- 16 cores, 30 GB RAM, Linux 7.3.9 (CachyOS), ext4. Rust 1.100.1 from the nix dev shell.
- Runtime suites use the existing `bench/*.sh` scripts in release mode, with 5 runs each. Values are medians.
- Build timings run in a fresh worktree target directory. Incremental timings append a `const` to one file, or change one function body, then rebuild `--bin lemon`.

## Build

| Metric | D0 |
| --- | ---: |
| clean `cargo build --all-targets` (dev), wall | 3m 28s |
| clean `cargo build --all-targets` (dev), user CPU | 44m 29s |
| clean `cargo build --release`, wall | 4m 18s |
| clean `cargo build --release`, user CPU | 21m 24s |
| release build peak RSS | 5.1 GiB |
| incremental dev, `const` appended to `api/models.rs` | 3.35 s |
| incremental dev, `const` appended to `components/chat/timeline.rs` | 3.33 s |
| incremental dev, function body edited in `api/models.rs` | 8.9 s |
| release binary, stripped | 96.5 MiB |
| dev binary | 1.67 GiB |
| `cargo nextest run` (571 tests) | 11.2 s |
| `cargo clippy --all-targets` (warm deps) | 1m 08s |

### Incremental rebuild after the model split (D2)

The same two edits, made in the old `src/api/models.rs` on the D0 commit and in `crates/fluxer-model/src/models.rs` after D2, each followed by `cargo build --bin lemon`. The body edit swaps `unwrap_or(&self.username)` for `unwrap_or(self.username.as_str())` in `User::display_name`. Each figure is the median of six rebuilds: three edits and three reverts.

| Edit | D0 | D2 |
| --- | ---: | ---: |
| function body in `models.rs` | 3.52 s | 3.62 s |
| `const` appended to `models.rs` | 3.35 s | 3.62 s |

Both edits sit at the floor set by linking the 1.7 GiB dev binary. The split adds about 0.1 to 0.3 s for the extra crate, and it saves nothing measurable. The 8.9 s D0 row came from a body edit that was not recorded, so this pair cannot reproduce it. Any rebuild-time gain has to come from moving heavy code out of the binary, which is D7 and D8 territory, and from the link step itself.

## Runtime suites

Medians of 5 runs on the D0 binary at `5a17566`.

### Gateway, WebRTC, SQLite: `bench/gateway_webrtc.sh`

| Field | D0 |
| --- | ---: |
| `ready_10_ms` | 7.696 |
| `ignored_10k_ms` | 2.824 |
| `messages_5k_ms` | 3.689 |
| `e2ee_h264_1k_ms` | 32.172 |
| `e2ee_av1_1k_ms` | 11.930 |
| `track_sid_1m_ms` | 2.419 |
| `sqlite_50_ms` | 1.735 |

### Startup and disk cache: `bench/startup.sh`

| Field | D0 |
| --- | ---: |
| `disk_cache_open_ms` (5 000 files) | 0.453 |
| `disk_cache_get_5k_ms` | 22.96 |
| `fonts_init_ms` | 0.07 |
| `emoji_font_find_ms` | 0.04 |

### Markup, timeline, pixel conversion: `bench/markup_video.sh`

| Field | D0 |
| --- | ---: |
| `markup_adv_ms` | 0.870 |
| `timeline_prepend_5k_ms` | 5.711 |
| `rgb_to_nv12_scaled_30_ms` | 32.217 |
| `rgb_to_nv12_1440p_30_ms` | 29.194 |
| `nv12_to_bgra_1440p_30_ms` | 15.727 |
| `lru_spin_600f_ms` | 0.012 |

The first run of `markup_adv_ms` read 4.9 ms. That run was cold, so the median ignores it.

### Channel list: `bench/channel_list.sh`

| Field | D0 |
| --- | ---: |
| `in_channel_30_us` | 0.215 |
| `render_300ch_ms` | 0.355 |
| `cross_guild_60_ms` (renders) | 1.549 (0) |
| `speaking_60_ms` (renders) | 19.962 (60) |

### Emoji text frame: `bench/emoji.sh`

| Field | D0 |
| --- | ---: |
| `cold_frame_ms` | 1.46 |
| `steady_median_ms` | 0.899 |
| `steady_p95_ms` | 0.944 |
| `emoji_render_only_us` | 79.2 |

### Audio: `bench/denoise_mixer.sh`, `bench/opus.sh`

| Field | D0 |
| --- | ---: |
| `stft_10k_ms` | 17.610 |
| `mixer_10spk_ms` | 9.240 |
| `routing_5k_ms` | 22.106 |
| `dpdf_speech_200_ms` | 176.874 |
| `enc_wall_ms` (15 speakers) | 42.21 |
| `dec_wall_ms` (15 speakers) | 71.32 |

### Inline video: `bench/inline_video.sh`

| Field | D0 |
| --- | ---: |
| `inline_cpu_ms` (121 frames) | 92.17 |
| `fullscreen_cpu_ms` (121 frames) | 48.68 |
| `ui_frame_median_ms` | 0.261 |
| `timeline_renders_in_60_frames` | 0 |

### Window: `bench/window.sh`

`examples/window_bench` runs under a headless gamescope at 60 Hz for 10 s. The figures are medians of 3 runs.

| Setup | fps | process CPU | main thread CPU | RSS |
| --- | ---: | ---: | ---: | ---: |
| image 1080p | 60.0 | 50.8 % | 6.5 % | 183.8 MiB |
| image 1440p | 60.0 | 93.0 % | 18.3 % | 224.1 MiB |
| hidden 1080p | 0 | 0.80 % | 0.09 % | 132.5 MiB |
| hidden 1440p | 0 | 1.31 % | 0.09 % | 139.5 MiB |

In the image runs most of the CPU is on `tokio-rt-worker` threads: 42.7 % of the 50.8 % at 1080p. The cause is not yet investigated.

### Image client memory hits: `image_client::bench` (`runtime::bench` before D3)

| Field | D0 |
| --- | ---: |
| `per_req_us` (1 000 hits over 50 keys) | 0.281 |

This benchmark never fills the 4 MiB memory budget, so it never measures eviction. D3 adds an eviction-heavy case before it touches the LRU.

### Image memory cache eviction: `image_client::bench::mem_cache_benchmark` (D3)

Puts 16 384 distinct 1 KiB items into the 4 MiB cache, so 4 096 stay resident and 12 288 puts evict, then reads the newest half 200 000 times. Run with `cargo test --release --bin lemon image_client::bench::mem_cache -- --ignored --nocapture`. Raw runs: [`benchmarks/d3/`](benchmarks/d3/).

| Field | Before (scan) | After (`hashlink::LinkedHashMap`) | Change |
| --- | ---: | ---: | ---: |
| `put_us`, mean over all puts | 3.012 | 0.068 | −97.7 % |
| `get_ns`, hit | 32.9 | 17.6 | −46.5 % |

The put cost was the full scan for the oldest entry, about 4 µs for each evicting put at 4 096 entries, all of it under the lock. Now eviction pops the front of the list. The faster hit is inferred, not profiled: the old map hashed with SipHash, while `hashlink` uses hashbrown's default hasher, and moving an entry to the back is a pointer swap. With 16 KiB avatars only 256 entries fit, so the old scan cost about 16 times less there. This worst case is real for emoji, which are small.

### Gateway, WebRTC, SQLite after the client move (D4)

`bench/gateway_webrtc.sh`, medians of 5. Before is `6a9014b`, the last commit with the client in the binary. After is `1ba5713`, with the client in `crates/fluxer-client` and each benchmark beside the code it measures. Raw runs: [`benchmarks/d4/`](benchmarks/d4/).

| Field | Before | After | Change |
| --- | ---: | ---: | ---: |
| `ready_10_ms` | 7.665 | 7.584 | −1.1 % |
| `ignored_10k_ms` | 2.699 | 2.640 | −2.2 % |
| `messages_5k_ms` | 3.859 | 3.848 | −0.3 % |
| `e2ee_h264_1k_ms` | 32.637 | 32.572 | −0.2 % |
| `e2ee_av1_1k_ms` | 12.320 | 12.275 | −0.4 % |
| `track_sid_1m_ms` | 2.625 | 2.921 | +11.3 % |
| `sqlite_50_ms` | 1.789 | 1.820 | +1.7 % |

The move changed no measured code. `track_sid_1m_ms` ranged from 2.410 to 3.074 ms before and from 2.870 to 3.258 ms after, and `voice::types` did not change, so the shift is inferred to come from the benchmark now running in its own test binary, not from the code. The script now runs the benchmarks one at a time: run in parallel, `sqlite_50_ms` read 2.147 ms against 1.712 ms serially.

The bounded event channel (`5a0cf6d`) needs no rerun. These benchmarks parse payloads directly and never touch the channel.

### Batched live events: proxy (D4, rejected)

The plan had `main_view` apply every ready gateway event in one entity update instead of one update per event. A proxy measured what that saves: 20 000 buffered events, each pushing to a vec and notifying one counting observer, run through a GPUI test app. Medians of 7, release build. Raw run and the benchmark as a patch on `5a0cf6d`: [`benchmarks/d4/live_batches.*`](benchmarks/d4/).

| Events per update | 1 | 16 | 64 | 256 |
| --- | ---: | ---: | ---: | ---: |
| Time for 20 000 events, ms | 2.958 | 0.501 | 0.381 | 0.352 |
| Observer runs | 20 000 | 1 250 | 313 | 79 |

An update costs about 0.13 µs of GPUI overhead, so batching would save about 2.6 ms per 20 000 events, plus whatever the observers do. The two observers in `main_view`, `sync_emote_menu` and the friends observer, recompute one permission flag and notify. Observers in other views were not measured. Frames do not improve either: with events already buffered, both loops run the whole burst without yielding, and GPUI redraws once per frame however many updates notified. The change was not made. D5 measures renders per event in the real views and revisits this if they are expensive.

### Timeline under live traffic: `bench/timeline.sh` (D5)

A timeline holding 5 000 messages takes, in order: 100 history pages, 2 000 live messages trimmed to 5 000, 2 000 edits and 10 000 lookups spread over the held range, 200 sends each overtaken by another message before it confirms, 500 deletes spread over the range, and 100 catch-ups with the newest page. Each field times one step. Medians of 5, release build. Before is `8c0ca6b`, the last commit before D5, with the benchmark copied in. After is `c548359`, with `MessageLog` and the D5 fixes. Each was built in its own target directory. Raw runs: [`benchmarks/d5/`](benchmarks/d5/).

| Field | Before | After | Change |
| --- | ---: | ---: | ---: |
| `prepend_5k_ms` | 5.211 | 4.879 | −6.4 % |
| `receive_2k_ms` | 1.971 | 1.775 | −10.0 % |
| `update_2k_ms` | 4.326 | 1.574 | −63.6 % |
| `index_of_10k_ms` | 13.427 | 0.639 | −95.2 % |
| `send_200_ms` | 0.419 | 0.414 | −1.3 % |
| `remove_500_ms` | 5.185 | 4.277 | −17.5 % |
| `catch_up_100_ms` | 0.185 | 0.189 | +1.8 % |

Before, a lookup checked the id set and then scanned from the newest message, about 2 500 rows on average over this spread. Now it binary searches the sorted ids, about 13 steps. That explains `index_of`. An edit pays the same lookup, and what remains of `update_2k_ms`, about 0.8 µs an edit, is inferred to be rebuilding the row's markup. A delete still shifts the rows behind it in the `VecDeque`, so the lookup is only part of `remove_500_ms`. `receive_2k_ms` ranged from 1.90 to 2.28 ms before and from 1.73 to 1.84 ms after. The saving is inferred to be the set insert that is gone, since live messages land at the tail either way. Sends, prepends and catch-ups did the same work in both, and moved within their ranges. The first `prepend_5k_ms` run of each was cold (8.3 and 7.2 ms), and the medians ignore it.

### Markup, timeline, pixel conversion after D5

`bench/markup_video.sh`, medians of 5, same two builds. The prepend now feeds its pages newest first, as scrolling back does. Oldest first, the id-ordered log keeps only the first page, so both sides were rerun with the new input. That is why `timeline_prepend_5k_ms` does not compare with the D0 table.

| Field | Before | After | Change |
| --- | ---: | ---: | ---: |
| `markup_adv_ms` | 0.926 | 0.811 | −12.4 % |
| `timeline_prepend_5k_ms` | 5.165 | 4.949 | −4.2 % |
| `rgb_to_nv12_scaled_30_ms` | 31.836 | 32.355 | +1.6 % |
| `rgb_to_nv12_1440p_30_ms` | 29.090 | 29.360 | +0.9 % |
| `nv12_to_bgra_1440p_30_ms` | 15.747 | 15.807 | +0.4 % |
| `lru_spin_600f_ms` | 0.012 | 0.011 | −8.3 % |

D5 did not touch the markup parser, the pixel conversion or the LRU. `markup_adv_ms` ranged from 0.79 to 0.95 ms before and from 0.81 to 0.87 ms after, so that change is noise.

### Renders per event (D5, not measured)

D5 did not change how views invalidate. `ChannelView` still notifies once for each change the log reports, and the friends entity still notifies once per event, or not at all when a presence update changes nothing, as before. Renders per event in the real views therefore move to D7, where the views themselves change.

### Startup and disk cache after D6

`bench/startup.sh`, medians of 5, release build. Before is `2feed3a`, the last commit before D6, with the put and rewrite timers copied into its benchmark. After is `4f4798a`. Each was built in its own target directory. Raw runs: [`benchmarks/d6/`](benchmarks/d6/).

| Field | Before | After | Change |
| --- | ---: | ---: | ---: |
| `disk_cache_open_ms` (5 000 files) | 0.475 | 0.036 | −92.4 % |
| `disk_cache_get_5k_ms` | 23.52 | 23.22 | −1.3 % |
| `disk_cache_put_5k_ms` | 116.32 | 122.85 | +5.6 % |
| `disk_cache_rewrite_5k_ms` | 160.66 | 165.71 | +3.1 % |
| `fonts_init_ms` | 0.07 | 0.07 | 0 % |
| `emoji_font_find_ms` | 0.05 | 0.05 | 0 % |

The drop in `disk_cache_open_ms` does not make startup faster. Before, opening the cache handed its scan to `RUNTIME.spawn_blocking`, and that was the first use of the lazily built Tokio runtime, so the timer included building it. Built on its own, the runtime took 0.476 ms (median of 5, range 0.372 to 0.518), which accounts for the whole drop. The app builds the runtime a moment later anyway. A put now reads the size of the file it replaces, which costs about 1.3 µs of the 25 µs a put takes. `disk_cache_put_5k_ms` ranged from 116.2 to 141.7 ms before and from 122.2 to 148.6 ms after, and the first run of each was the slow one.

### Gateway, WebRTC, SQLite after D6

`bench/gateway_webrtc.sh`, medians of 5, same two builds. The after runs are marked `-dirty` because docs were being edited while they ran. No source file differed.

| Field | Before | After | Change |
| --- | ---: | ---: | ---: |
| `ready_10_ms` | 7.425 | 7.575 | +2.0 % |
| `ignored_10k_ms` | 2.633 | 2.711 | +3.0 % |
| `messages_5k_ms` | 3.831 | 3.744 | −2.3 % |
| `e2ee_h264_1k_ms` | 31.991 | 32.335 | +1.1 % |
| `e2ee_av1_1k_ms` | 11.837 | 12.394 | +4.7 % |
| `track_sid_1m_ms` | 2.737 | 2.897 | +5.8 % |
| `sqlite_50_ms` | 1.755 | 1.795 | +2.3 % |

D6 changed none of this code except where the settings benchmark gets its store from. Each field's ranges overlap before and after. For example, `e2ee_av1_1k_ms` ran 11.81 to 12.26 ms before and 11.74 to 12.94 ms after, and `sqlite_50_ms` ran 1.710 to 1.883 ms before and 1.710 to 1.920 ms after.

### Incremental rebuild after the storage split (D6)

The D2 method: an edit to `store.rs`, then `cargo build --bin lemon`. Before, the file was `src/store.rs` on `2feed3a`. After, it is `crates/lemon-storage/src/store.rs`. The body edit swaps `.bind(&session.instance)` for `.bind(session.instance.as_str())` in `save_session`. Each figure is the median of six rebuilds: three edits and three reverts. Raw timings: [`benchmarks/d6/`](benchmarks/d6/).

| Edit | Before | After |
| --- | ---: | ---: |
| function body in `store.rs` | 11.49 s | 12.86 s |
| `const` appended to `store.rs` | 3.37 s | 3.65 s |

The split saves nothing here. `cargo build --timings` on one body edit after D6 gave `lemon-storage` 0.08 s and the `lemon` binary 12.17 s of the 12.53 s total, so an edit to storage still rebuilds the binary. The `const` edit costs about 0.3 s more, about what D2 found an extra crate costs. The body edit ranges overlap: 11.08 to 13.88 s before, 11.61 to 15.44 s after. Why this body edit costs the binary about 12 s, against 3.6 s for the D2 model edit, was not traced.

## Gaps

These measurements are still missing. Each will be filled in by the milestone that owns the code:

- idle and steady-state RSS of the real app, and task counts. This needs a signed-in session against a real server, so it will be taken by hand or by extending `examples/window_bench` (D7)
- gateway event throughput into the real views, end to end, and renders per event (D7, where the views change; D5 left invalidation as it was)
- channel switching and scrolling frame times (D7)
- `heaptrack` and `perf` are not in the dev shell. Allocation profiling will use `dhat` behind a dev feature when a milestone needs it.
