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

### Incremental rebuild after the theme and components split (D7)

The D2 method: an edit, then `cargo build --bin lemon`. The body edit puts `std::hint::black_box(());` at the top of a function, and the `const` edit appends one. Each figure is the median of six rebuilds: three edits and three reverts. Before is `03282d6`, the last commit before D7. Raw timings: [`benchmarks/d7/`](benchmarks/d7/).

| Edit | Before | After |
| --- | ---: | ---: |
| function body in the theme tokens (`design/tokens.rs`, now `lemon-theme`) | 8.26 s | 4.05 s |
| `const` in the theme tokens | 3.40 s | 3.64 s |
| function body in smooth scroll (now `lemon-components`) | 8.13 s | 4.01 s |
| `const` in smooth scroll | 3.38 s | 3.89 s |
| function body in `chat/timeline.rs` (still in the binary) | 9.18 s | 8.76 s, 9.33 s |
| `const` in `chat/timeline.rs` | 3.71 s | 3.17 s, 3.43 s |

An edit inside the theme or a widget now rebuilds in half the time. `cargo build --timings` on one theme body edit gave `lemon-theme` 0.65 s, `lemon-components` 0.56 s and the binary 2.96 s, 4.23 s in all. The binary still rebuilds, but its own sources are unchanged, so incremental compilation reuses most of it. That leaves about what a `const` edit costs. Before, the same edit recompiled the one crate that held everything. A `const` edit costs 0.2 to 0.5 s more than before, about what D2 found an extra crate costs.

An edit to a view gains nothing, which is why `lemon-ui` waits ([target.md](target.md)). The timeline figures were taken in one session, under the same load. The 9.18 s baseline is a rerun of `03282d6`, and the two after figures are two runs. A first baseline taken earlier that day under a lighter load read 7.94 s. The body edit ranges overlap: 8.74 to 9.89 s before, 8.53 to 9.91 s after.

### Runtime suites after D7

Medians of 5, release build, before (`03282d6`) and after run back to back in one session. After is `40602b3` for the channel list and the timeline, and `3b97d25` for emoji and markup, whose runs are marked `-dirty` because docs were being edited. No source file differed. D7 moved code between crates and changed four widgets' inputs. It changed no reducer, layout or paint logic. Raw runs: [`benchmarks/d7/`](benchmarks/d7/).

| Field | Before | After | Change | Ranges, before / after |
| --- | ---: | ---: | ---: | --- |
| `cross_guild_60_ms` (renders) | 1.533 (0) | 1.559 (0) | +1.7 % | 1.49–1.55 / 1.53–2.32 |
| `speaking_60_ms` (renders) | 20.133 (60) | 20.155 (60) | +0.1 % | 20.05–21.18 / 19.94–22.13 |
| `render_300ch_ms` | 0.355 | 0.364 | +2.5 % | 0.353–0.369 / 0.357–0.379 |
| `in_channel_30_us` | 0.155 | 0.156 | +0.6 % | |
| `receive_2k_ms` | 1.866 | 1.913 | +2.5 % | 1.82–2.22 / 1.88–2.11 |
| `update_2k_ms` | 1.681 | 1.908 | +13.5 % | 1.66–2.10 / 1.70–2.05 |
| `send_200_ms` | 0.429 | 0.445 | +3.8 % | 0.423–0.461 / 0.433–0.455 |
| `prepend_5k_ms` | 5.618 | 5.188 | −7.7 % | 5.04–8.71 / 5.12–7.40 |
| `remove_500_ms` | 4.298 | 4.304 | +0.1 % | |
| `index_of_10k_ms` | 0.622 | 0.627 | +0.9 % | |
| `catch_up_100_ms` | 0.193 | 0.193 | +0.1 % | |
| emoji `steady_median_ms` | 0.928 | 0.886 | −4.5 % | 0.898–0.966 / 0.882–0.891 |
| emoji `emoji_render_only_us` | 80.9 | 79.1 | −2.2 % | 79.8–83.2 / 78.1–82.3 |
| emoji `svg_arrival_frame_ms` | 1.711 | 1.009 | −41 % | 0.99–2.08 / 0.98–1.31 |
| `markup_adv_ms` | 0.905 | 0.863 | −4.6 % | 0.75–3.35 / 0.83–2.63 |

None of these is a change D7 made. Each range overlaps, apart from the emoji frame's, which misses by 7 µs. The rows `update_2k_ms` and `prepend_5k_ms` move in opposite directions, though they run the same log code. For a reading of the noise, `bench/markup_video.sh` also times the pixel conversion, which D7 did not touch and which stays in the binary. It ran 3 to 7 % slower in the after run, which came second: `rgb_to_nv12_scaled_30_ms` went from 32.35 to 33.81 ms, and the ranges do not overlap. The emoji bench now builds `lemon-components` alone, so before and after are different test binaries. The custom emoji URL function that replaced the media client is not exercised, because the bench draws no custom emoji.

Renders per event are unchanged: 60 voice joins in another guild cause no render, and 60 speaking changes in the open guild cause 60. The audit behind the other views is in [current.md](current.md).

### Window after D7

`bench/window.sh` with both builds passed in, so each setup ran before, then after, three times over. The `revision` field in the raw file names the checkout the script ran from. The build is told apart by `label` and `binary_sha256`. `examples/window_bench` draws no Lemon view, so D7 could reach it only through the build.

| Setup | CPU before | CPU after | main thread | RSS before | RSS after |
| --- | ---: | ---: | ---: | ---: | ---: |
| image 1080p | 49.9 % | 49.7 % | 6.39 → 6.44 % | 140.6 MiB | 138.3 MiB |
| image 1440p | 94.1 % | 93.9 % | 18.3 → 17.9 % | 180.7 MiB | 161.4 MiB |
| hidden 1080p | 0.81 % | 0.82 % | 0.10 → 0.10 % | 97.9 MiB | 97.8 MiB |
| hidden 1440p | 1.37 % | 1.26 % | 0.10 → 0.10 % | 104.8 MiB | 104.8 MiB |

The image 1440p RSS ranged from 175 to 190 MiB before and from 161 to 195 MiB after, so that row is noise. A first attempt ran the two builds in separate sessions. That attempt showed the hidden window 7 to 9 MiB larger after. Interleaved, the difference is gone, so it was drift between sessions. The D0 table above reads 35 to 45 MiB higher, likely for the same reason. That was not checked.

### Incremental rebuild after the voice and video split (D8)

The D7 method: an edit, then `cargo build --bin lemon`, six rebuilds each. Before is `4655dc7`, the last D7 commit. After is `7593588`. Raw timings: [`benchmarks/d8/`](benchmarks/d8/).

| Edit | Before | After | Ranges, before / after |
| --- | ---: | ---: | --- |
| function body in the video encoder (now `lemon-video`) | 8.48 s | 5.85 s | 8.16–12.31 / 5.50–8.68 |
| `const` in the video encoder | 3.36 s | 5.39 s | 3.05–4.64 / 4.58–6.90 |
| function body in the mixer (now `lemon-voice`) | 8.26 s | 4.35 s | 7.93–9.92 / 3.36–5.63 |
| `const` in the mixer | 3.41 s | 4.02 s | 3.02–3.65 / 3.57–4.80 |

A real edit to media code rebuilds in 31 to 47 % less time. A new `const` in `lemon-video` costs 2 s more. `cargo build --timings` over three such edits shows why: three crates rebuild one after the other, `lemon-video` in 0.5 to 1.7 s, `lemon-voice` in 0.8 to 0.9 s and the binary in 2.9 to 3.4 s. The binary's share alone is about what the whole edit cost before.

### Runtime suites after D8

Medians of 5, release build, `4655dc7` against `7593588`, run back to back in one session. D8 moved the media code into crates and grouped files by feature, and it changed no kernel, codec or mixer logic. Raw runs: [`benchmarks/d8/`](benchmarks/d8/).

| Field | Before | After | Change | Ranges, before / after |
| --- | ---: | ---: | ---: | --- |
| `ready_10_ms` | 7.410 | 7.577 | +2.3 % | 7.37–7.50 / 7.47–8.22 |
| `messages_5k_ms` | 3.813 | 3.888 | +2.0 % | 3.81–3.87 / 3.79–3.92 |
| `ignored_10k_ms` | 2.644 | 2.676 | +1.2 % | 2.62–2.67 / 2.64–2.69 |
| `e2ee_h264_1k_ms` | 31.81 | 30.62 | −3.7 % | 31.74–32.07 / 30.20–31.37 |
| `e2ee_av1_1k_ms` | 11.88 | 12.15 | +2.3 % | 11.79–12.02 / 11.84–12.43 |
| `track_sid_1m_ms` | 2.960 | 2.835 | −4.2 % | 2.50–2.98 / 2.63–3.09 |
| `sqlite_50_ms` | 1.796 | 1.789 | −0.4 % | 1.75–1.85 / 1.73–2.12 |
| `dpdf_speech_200_ms` | 178.1 | 180.3 | +1.2 % | 177.0–179.5 / 178.5–182.8 |
| `mixer_10spk_ms` | 9.385 | 9.605 | +2.3 % | 9.36–10.64 / 9.31–10.12 |
| `routing_5k_ms` | 22.30 | 22.30 | 0 % | 22.04–23.02 / 22.05–22.83 |
| `hz144_to_60_ms` | 63.72 | 63.39 | −0.5 % | 63.53–64.36 / 63.33–63.79 |
| `inline_cpu_ms` | 92.39 | 90.55 | −2.0 % | 89.80–98.35 / 88.55–92.23 |
| `fullscreen_cpu_ms` | 47.84 | 47.68 | −0.3 % | 45.25–48.48 / 47.49–50.06 |
| `ui_frame_median_ms` | 0.248 | 0.251 | +1.2 % | 0.237–0.274 / 0.238–0.259 |
| `drop_call_us` | 6.8 | 12.1 | +78 % | 6.6–8.1 / 10.4–13.3 |
| `rgb_to_nv12_scaled_30_ms` | 31.76 | 33.16 | +4.4 % | 31.63–32.15 / 32.67–35.07 |
| `rgb_to_nv12_1440p_30_ms` | 29.03 | 34.18 | +18 % | 28.97–29.52 / 33.91–34.41 |
| `nv12_to_bgra_1440p_30_ms` | 15.67 | 18.71 | +19 % | 15.47–15.93 / 18.68–18.83 |

Most rows moved by less than 5 %. Three did not:

- **Pixel conversion** got 18 and 19 % slower, which is 0.17 ms and 0.10 ms per 1440p frame. Twenty alternating pairs of runs confirmed it. The source is not the cause: the same `lemon-video` source, built again in a second checkout, ran at the old speed (29.1 and 15.7 ms). Moving the buffers changed nothing. The speed depends on the built binary, which points to code layout, but the mechanism was not traced.
- **`drop_call_us`** is 5 µs more per closed player. The player's code changed only in imports and tests, so the cause is unknown. It runs once per player.
- **AV1 on the GPU at 1440p** had two slow first runs after the change (14.9 and 48.8 fps, where 60 is normal). Twelve more runs of the new build had four slow ones. Then 18 alternating runs of each build had none. Nothing in the encoder's logic changed, so something else on the GPU is the likely cause. The old build was not running during a slow spell, so that is not proven.

The other codec setups kept their frame rate, in three runs each: 60 fps with a GPU encoder at 1080p and 1440p, 17.5 → 17.8 and 10.3 → 10.5 fps with H.264 on the CPU, 63.8 → 64.5 and 48.0 → 49.8 fps with AV1 on the CPU.

### Performance libraries (D8, none adopted)

Candidates were timed against the code they would replace, on the same inputs. Medians of 5. [`libraries.patch`](benchmarks/d8/libraries.patch) holds the benches. Their raw output was not kept.

| Work | Today | Candidate |
| --- | ---: | ---: |
| 1440p frame, BGRx to NV12, as the app runs it | 1.91 ms | |
| the same with a reused output buffer | 0.95 ms | `yuv` Balanced 0.48 ms, Fast 0.33 ms |
| 1440p frame, NV12 to BGRA | 0.50 ms | `yuv` Balanced 0.48 ms, Fast 0.36 ms |
| parse a 550 KB READY | 0.73 ms with `serde_json` | `simd-json` 0.67 ms, before it builds any struct |
| the same with `mimalloc` | 0.69 ms | `simd-json` 0.47 ms, before it builds any struct |

- **`yuv` is worth it for CPU screen capture, later.** Half of the 1.91 ms is the fresh buffer: `main.rs` makes glibc return freed images to the system, so each frame faults its pages in again. A pool of buffers plus `yuv` Balanced would bring a frame to about 0.5 ms. Colours stay within 2 of 255 of today's. `yuv` Fast shifts brightness by about 1, so it is out. At 60 fps this would save about 8 % of one core, and only for captures that cannot use the GPU. The user chose to leave it for now.
- **`simd-json` and `sonic-rs`**: a READY arrives once per session and parses in under a millisecond, and a message takes 0.77 µs. `sonic-rs` asks for `target-cpu=native`, which a released binary cannot use. It was not timed.
- **`nom` and `winnow`**: no parser of ours shows up as a cost, so they were not timed.
- **`mimalloc`** saves 6 % of a READY and nothing on a message, and would drop the glibc setting above, which is there to keep memory low.

## Gaps

These measurements are still missing. Each will be filled in by the milestone that owns the code:

- idle and steady-state RSS of the real app, and task counts. This needs a signed-in session against a real server, so it will be taken by hand or by extending `examples/window_bench`. D7 did not take it: the window bench draws no Lemon view (D9)
- gateway event throughput into the real views, end to end. Renders per event are counted for the channel list only. The other views were audited by reading the code ([current.md](current.md)) (D9)
- channel switching and scrolling frame times. They need the views under a real window, which waits for `lemon-ui` (D9)
- `heaptrack` and `perf` are not in the dev shell. Allocation profiling will use `dhat` behind a dev feature when a milestone needs it.
