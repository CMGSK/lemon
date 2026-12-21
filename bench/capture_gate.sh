#!/usr/bin/env bash
# Runs the screen-capture FPS gate benchmark in release mode.
# `nix develop -c bench/capture_gate.sh [out.jsonl] [repeats]`
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/bench/capture_gate.jsonl}
repeats=${2:-3}
[[ $repeats =~ ^[1-9][0-9]*$ ]] || { echo "repeats must be positive" >&2; exit 1; }
revision=$(git rev-parse HEAD)
if ! git diff --quiet HEAD; then revision+=-dirty; fi
if [[ -s $out ]]; then
  echo "Refusing to mix benchmark runs. Choose a fresh output file ($out exists)." >&2
  exit 1
fi
mkdir -p "$(dirname "$out")"
binary=$(cargo test --release --locked -p lemon-video --lib --no-run --message-format=json-render-diagnostics |
  jq -er 'select(.reason == "compiler-artifact" and .target.name == "lemon_video" and .profile.test and .executable != null) | .executable')
digest=$(sha256sum "$binary" | cut -d' ' -f1)

for ((i = 1; i <= repeats; i++)); do
  line=$("$binary" --ignored --nocapture screen_capture::stream::bench | grep '^BENCH ' | cut -c7-)
  if [[ -z $line ]]; then
    echo "run $i: failed" >&2
    exit 1
  fi
  jq -ce --arg digest "$digest" --arg revision "$revision" --argjson run "$i" \
    '. + {schema: 1, binary_sha256: $digest, revision: $revision, run: $run}' <<<"$line" >>"$out"
  echo "run $i: $(jq -r '"240Hz->30fps \(.hz240_to_30_ms) ms (\(.hz240_to_30_frames)f) | 240Hz->15fps \(.hz240_to_15_ms) ms (\(.hz240_to_15_frames)f) | 144Hz->30fps \(.hz144_to_30_ms) ms (\(.hz144_to_30_frames)f) | 144Hz->60fps \(.hz144_to_60_ms) ms (\(.hz144_to_60_frames)f) | dmabuf_mmap=\(.dmabuf_map_buffers)"' <<<"$line")"
done
