#!/usr/bin/env bash
# Runs the headless GPUI full-frame EmojiText benchmark in release mode and
# appends each result to a JSON lines file. Needs the dev shell:
# `nix develop -c bench/emoji.sh`.
#
#   bench/emoji.sh [out.jsonl] [repeats]
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/bench/emoji.jsonl}
repeats=${2:-3}
[[ $repeats =~ ^[1-9][0-9]*$ ]] || { echo "repeats must be positive" >&2; exit 1; }
revision=$(git rev-parse HEAD)
if ! git diff --quiet HEAD; then revision+=-dirty; fi
if [[ -s $out ]]; then
  echo "Refusing to mix benchmark runs. Choose a fresh output file ($out exists)." >&2
  exit 1
fi
mkdir -p "$(dirname "$out")"
binary=$(cargo test --release --locked -p lemon-components --lib --no-run --message-format=json-render-diagnostics |
  jq -er 'select(.reason == "compiler-artifact" and .target.name == "lemon_components" and .profile.test and .executable != null) | .executable')
digest=$(sha256sum "$binary" | cut -d' ' -f1)

for ((i = 1; i <= repeats; i++)); do
  line=$("$binary" --ignored --nocapture emoji_text::bench | grep '^BENCH ' | cut -c7-)
  if [[ -z $line ]]; then
    echo "run $i: failed" >&2
    exit 1
  fi
  jq -ce --arg digest "$digest" --arg revision "$revision" --argjson run "$i" \
    '. + {schema: 1, binary_sha256: $digest, revision: $revision, run: $run}' <<<"$line" >>"$out"
  echo "run $i: $(jq -r '"font=\(.emoji_font_ready) | cold \(.cold_frame_ms) ms | svg \(.svg_arrival_frame_ms) ms | EmojiText::render \(.emoji_render_only_us) us | full frame \(.steady_median_ms) ms (p95 \(.steady_p95_ms) ms) | highlights \(.highlights_120_spans_us) us | seg \(.segment_non_emoji_us) us"' <<<"$line")"
done
