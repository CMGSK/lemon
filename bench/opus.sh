#!/usr/bin/env bash
# Runs the 15-speaker Opus encode/decode benchmark in release mode.
# `nix develop -c bench/opus.sh [out.jsonl] [repeats]`
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/bench/opus.jsonl}
repeats=${2:-3}
[[ $repeats =~ ^[1-9][0-9]*$ ]] || { echo "repeats must be positive" >&2; exit 1; }
revision=$(git rev-parse HEAD)
if ! git diff --quiet HEAD; then revision+=-dirty; fi
if [[ -s $out ]]; then
  echo "Refusing to mix benchmark runs. Choose a fresh output file ($out exists)." >&2
  exit 1
fi
mkdir -p "$(dirname "$out")"
binary=$(cargo test --release --locked -p lemon-voice --lib --no-run --message-format=json-render-diagnostics |
  jq -er 'select(.reason == "compiler-artifact" and .target.name == "lemon_voice" and .profile.test and .executable != null) | .executable')
digest=$(sha256sum "$binary" | cut -d' ' -f1)

for ((i = 1; i <= repeats; i++)); do
  line=$("$binary" --ignored --nocapture audio::opus::bench | grep '^BENCH ' | cut -c7-)
  if [[ -z $line ]]; then
    echo "run $i: failed" >&2
    exit 1
  fi
  jq -ce --arg digest "$digest" --arg revision "$revision" --argjson run "$i" \
    '. + {schema: 1, binary_sha256: $digest, revision: $revision, run: $run}' <<<"$line" >>"$out"
  echo "run $i: $(jq -r '"threads +\(.peak_threads_delta) | enc_setup \(.enc_setup_ms) ms | enc \(.enc_wall_ms) ms (cpu \(.enc_cpu_ms) ms) | dec_setup \(.dec_setup_ms) ms | dec \(.dec_wall_ms) ms (cpu \(.dec_cpu_ms) ms) | teardown \(.teardown_ms) ms"' <<<"$line")"
done
