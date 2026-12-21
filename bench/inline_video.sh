#!/usr/bin/env bash
# Runs the inline video playback benchmark in release mode and appends each
# result to a JSON lines file. Needs the dev shell:
# `nix develop -c bench/inline_video.sh`.
#
#   bench/inline_video.sh [out.jsonl] [repeats]
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/bench/inline_video.jsonl}
repeats=${2:-3}
[[ $repeats =~ ^[1-9][0-9]*$ ]] || { echo "repeats must be positive" >&2; exit 1; }
revision=$(git rev-parse HEAD)
if ! git diff --quiet HEAD; then revision+=-dirty; fi
if [[ -s $out ]]; then
  echo "Refusing to mix benchmark runs. Choose a fresh output file ($out exists)." >&2
  exit 1
fi
mkdir -p "$(dirname "$out")"
binary=$(cargo test --release --locked --bin lemon --no-run --message-format=json-render-diagnostics |
  jq -er 'select(.reason == "compiler-artifact" and .target.name == "lemon" and .profile.test and .executable != null) | .executable')
digest=$(sha256sum "$binary" | cut -d' ' -f1)

for ((i = 1; i <= repeats; i++)); do
  line=$("$binary" --ignored --nocapture media::player::bench | grep '^BENCH ' | cut -c7-)
  if [[ -z $line ]]; then
    echo "run $i: failed" >&2
    exit 1
  fi
  jq -ce --arg digest "$digest" --arg revision "$revision" --argjson run "$i" \
    '. + {schema: 1, binary_sha256: $digest, revision: $revision, run: $run}' <<<"$line" >>"$out"
  echo "run $i: $(jq -r '"inline_cpu \(.inline_cpu_ms) ms (\(.inline_frames)f) | full_cpu \(.fullscreen_cpu_ms) ms (\(.fullscreen_frames)f) | open \(.open_call_us) us | drop \(.drop_call_us) us | timeline_renders \(.timeline_renders_in_60_frames)/60 | ui_frame \(.ui_frame_median_ms) ms (60f total \(.ui_60_frames_total_ms) ms)"' <<<"$line")"
done
