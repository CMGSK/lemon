# Voice recovery checks

Run the default suite first. The room tests use loopback WebSockets, generated SDP and synthetic track IDs. They do not open a microphone.

```sh
nix develop -c cargo test --locked --all-targets
```

The following checks need the local LiveKit server, OpenSSL, VA-API and EGL. The TURN test creates a short-lived certificate, trusts it only inside the test client and sends datagrams both ways through an authenticated TLS allocation.

```sh
nix develop -c cargo test --locked --bin lemon -- --ignored --skip live_tests::bench --test-threads=1 voice::live_tests:: voice::screen_capture::gpu:: authenticated_turn_over_tls
```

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
