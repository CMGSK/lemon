#!/usr/bin/env bash
# Runs the markup, Timeline, 1440p pixel conversion, and ImageLru benchmark in release mode.
# `nix develop -c bench/markup_video.sh [out.jsonl] [repeats]`
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/bench/markup_video.jsonl}
repeats=${2:-3}
[[ $repeats =~ ^[1-9][0-9]*$ ]] || { echo "repeats must be positive" >&2; exit 1; }
revision=$(git rev-parse HEAD)
if ! git diff --quiet HEAD; then revision+=-dirty; fi
if [[ -s $out ]]; then
  echo "Refusing to mix benchmark runs. Choose a fresh output file ($out exists)." >&2
  exit 1
fi
mkdir -p "$(dirname "$out")"
test_binary() {
  cargo test --release --locked "$@" --no-run --message-format=json-render-diagnostics |
    jq -er "select(.reason == \"compiler-artifact\" and .profile.test and .executable != null) | .executable"
}
binary=$(test_binary --bin lemon)
video=$(test_binary -p lemon-video --lib)
digest=$(cat "$binary" "$video" | sha256sum | cut -d" " -f1)

for ((i = 1; i <= repeats; i++)); do
  line=$({
    "$binary" --ignored --nocapture chat::markup_bench
    "$video" --ignored --nocapture bench::
  } | grep "^BENCH " | cut -c7- | jq -sc "add")
  if [[ -z $line || $line == null ]]; then
    echo "run $i: failed" >&2
    exit 1
  fi
  jq -ce --arg digest "$digest" --arg revision "$revision" --argjson run "$i" \
    '. + {schema: 1, binary_sha256: $digest, revision: $revision, run: $run}' <<<"$line" >>"$out"
  echo "run $i: $(jq -r '"markup_adv \(.markup_adv_ms) ms | timeline_5k \(.timeline_prepend_5k_ms) ms | rgb2nv12_1080p \(.rgb_to_nv12_scaled_30_ms) ms | rgb2nv12_1440p \(.rgb_to_nv12_1440p_30_ms) ms | nv12_2_bgra_1440p \(.nv12_to_bgra_1440p_30_ms) ms | lru_spin \(.lru_spin_600f_ms) ms"' <<<"$line")"
done
