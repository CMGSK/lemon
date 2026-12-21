# Voice recovery checks

Run the default suite first. The room tests use loopback WebSockets, generated SDP and synthetic track IDs. They do not open a microphone.

```sh
nix develop -c cargo nextest run --workspace
```

The following checks need the local LiveKit server, OpenSSL, VA-API and EGL. The TURN test creates a short-lived certificate, trusts it only inside the test client and sends datagrams both ways through an authenticated TLS allocation.

```sh
nix develop -c cargo test --locked -p lemon-voice --lib -- --ignored --skip live_tests::bench --test-threads=1 live_tests:: authenticated_turn_over_tls
nix develop -c cargo test --locked -p lemon-video --lib -- --ignored --test-threads=1 screen_capture::gpu::
```

The restart test uses a temporary runtime directory and a private PipeWire server. It verifies input and output availability through an outage without connecting to the desktop's audio devices.

```sh
nix develop -c cargo test --locked -p lemon-voice --lib devices_recover_after_pipewire_restart -- --ignored
```

## Audio failure checks

- Deafen while signaling waits for an answer. The next local mix must be silent, including PCM already queued. Undeafening restores the user's separate mute setting.
- Delay a desktop audio acknowledgement. The encoder must discard everything captured before publication and partial frames older than 100 ms.
- Stop a remote decoder or the desktop audio capture worker. Recovery retries after 1, 2 and 4 seconds. Leaving the track cancels pending recovery. A screen share keeps its video when audio fails.
- PipeWire retries failed streams every three seconds. The call bar shows device failures separately from a missing share audio track. A listen-only connection has no microphone requirement.

## Where to make changes

The public entry point is `crates/lemon-voice/src/connection.rs`. Keep UI requests there; `src/voice/call.rs` turns them into GPUI state. The session owns network effects and audio and video workers own their respective media paths.

| Responsibility | Owner under `crates/lemon-voice/src` | Invariant to preserve |
| --- | --- | --- |
| Join, recover and leave | `connection/session.rs` | Closing is terminal. Mute and stop revoke transmission before queued commands run. Each failed restoration invalidates temporary routes again. |
| Microphone and remote audio | `connection/audio.rs`, `audio_io/` | The session owns devices. Decoder callbacks can write only to registered mixer tracks. Retire the old callback before reusing a SID. |
| Reconnection | `rtc/room/reconnect.rs` | Treat a server rejection as terminal. Retry failed restorations on fresh peers and reset the retry budget after success. |
| Local tracks and SDP | `rtc/room/publisher.rs`, `rtc/room/negotiation.rs` | Serialize mutations and allow one pending reply. Match a track by CID. The room driver must keep servicing replies during restoration. |
| Network input | `rtc/ice.rs`, `rtc/peer.rs` | The transport owns sockets, discovery and the disconnect deadline. Feed each input to str0m and drain its outputs before the next input. |
| Rate control | `rate_controller.rs` | Combine the configured ceiling with the uplink estimate and audio reserve. Use the applied rate when reopening an encoder. |
| Screen publishing | `share.rs`, `share/` | The publisher owns track changes. Retune bitrate in place. Stop and join the previous video worker before replacing its track. Desktop audio has a separate lifetime. |
| Codec and memory layout | `crates/lemon-video/src/video/` | Use the same backend selection for VA capture planning and encoder startup. Validate the entire plane span before handing a DMA-BUF descriptor to the renderer. |
| Watching | `screenshare.rs`, `screenshare/subscription.rs`, `forward/` | Keep viewing intent across peer changes. Wait for a confirmed video MID before starting a decoder. Each forwarder owns its recovery state, frame gate and stats. Reject late frames after the gate closes. |

### Trace a failed reconnect

1. Check whether signaling resumed the existing peers or the driver replaced them. A resume keeps the current routes. Its first sync message must include subscription and visibility changes made during the handshake. A replacement clears the old routes under the same lock that installs the peers.
2. Follow the stable local track handle through its new SID, MID and payload type. A stale track acknowledgement must leave the current request pending. The room driver announces recovery after local restoration succeeds.
3. Check that the selected participant resolves to the new remote publications. A reused SID can still require a new decoder. If frames arrive but playback stalls, compare the stage ages below.
4. On leave, verify that transmission permission expires immediately. Thread joins run on the blocking pool. A closed gate must reject late decoder output while those joins finish.

## Reading stream statistics

The four ages are measured on the viewer's monotonic clock. Compare them while a moving screen is visible. A hidden view stops its decoder and a still desktop intentionally sends fewer frames.

| Observation | First place to check |
| --- | --- |
| All four ages rise together | Publisher, subscription or ICE path |
| Frames arrive but submissions stop | Expired frames, packet gaps or waiting for a keyframe |
| Submissions continue but decoded output stops | Decoder progress and software fallback |
| Decoded output continues but presentation stops | Surface visibility and presentation scheduling |
| DMA-BUF decoder output with CPU uploads | Renderer import failure or disabled import |

DMA-BUF imports count successful two-plane imports. Uploads count visible NV12 payload bytes submitted to the GPU. Neither metric measures internal driver copies.

## Checks with two or more clients

Use synthetic audio and a test window. Observe the receiving client independently of the sender's UI.

- Join muted, join deafened, and leave while track publication is pending. Verify no microphone audio arrives. After unmuting, verify only newly captured samples play.
- Play a test tone through desktop sharing. Change resolution and stop during renegotiation. Verify output stops without waiting for a signaling reply. Start a new share and check for old audio or frames.
- Change the sender's network while signaling stays connected. Check that a transient ICE interruption clears and a sustained one leads to a fresh session. Toggle mute during restoration and verify the replacement track's state.
- Watch, hide, show and unwatch repeatedly. After warm-up, sample resident memory, thread count and open descriptors at the same idle point in each cycle. Investigate sustained growth across cycles.
- Repeat with several speaking participants, a relay-only deployment and each supported GPU. Record hardware, driver, codec, resolution, frame rate, upload rate, freezes and recovery times. Keep benchmark files separate for each revision.
