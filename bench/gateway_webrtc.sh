#!/usr/bin/env bash
# Runs the Gateway JSON, WebRTC E2EE, TrackSid, and SQLite WAL benchmark in release mode.
# `nix develop -c bench/gateway_webrtc.sh [out.jsonl] [repeats]`
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/bench/gateway_webrtc.jsonl}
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
  line=$("$binary" --ignored --nocapture api::gateway::bench | grep '^BENCH ' | cut -c7-)
  if [[ -z $line ]]; then
    echo "run $i: failed" >&2
    exit 1
  fi
  jq -ce --arg digest "$digest" --arg revision "$revision" --argjson run "$i" \
    '. + {schema: 1, binary_sha256: $digest, revision: $revision, run: $run}' <<<"$line" >>"$out"
  echo "run $i: $(jq -r '"ready_10 \(.ready_10_ms) ms | ignored_10k \(.ignored_10k_ms) ms | messages_5k \(.messages_5k_ms) ms | e2ee_h264_1k \(.e2ee_h264_1k_ms) ms | e2ee_av1_1k \(.e2ee_av1_1k_ms) ms | track_sid_1m \(.track_sid_1m_ms) ms | sqlite_50 \(.sqlite_50_ms) ms"' <<<"$line")"
done
