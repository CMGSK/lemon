#!/usr/bin/env bash
# Runs the cold startup & DiskCache benchmark in release mode.
# `nix develop -c bench/startup.sh [out.jsonl] [repeats]`
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/bench/startup.jsonl}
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
  line=$("$binary" --ignored --nocapture startup_bench | grep '^BENCH ' | cut -c7-)
  if [[ -z $line ]]; then
    echo "run $i: failed" >&2
    exit 1
  fi
  jq -ce --arg digest "$digest" --arg revision "$revision" --argjson run "$i" \
    '. + {schema: 1, binary_sha256: $digest, revision: $revision, run: $run}' <<<"$line" >>"$out"
  echo "run $i: $(jq -r '"cache_open \(.disk_cache_open_ms) ms | get_5k \(.disk_cache_get_5k_ms) ms | put_5k \(.disk_cache_put_5k_ms) ms | rewrite_5k \(.disk_cache_rewrite_5k_ms) ms | fonts_init \(.fonts_init_ms) ms | emoji_font \(.emoji_font_find_ms) ms (found=\(.emoji_font_found))"' <<<"$line")"
done
