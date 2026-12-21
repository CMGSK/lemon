#!/usr/bin/env bash
# Runs the Gateway JSON, WebRTC E2EE, TrackSid, and SQLite WAL benchmarks in release mode.
# Each lives beside the code it measures; one run merges their BENCH lines into one JSON line.
# They run one at a time, since concurrent benchmarks slow each other down.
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

# Test binary for each target, then the benchmark modules it holds.
declare -A filters=(
  [fluxer_client]="gateway::inbound::bench"
  [lemon]="settings::bench"
  [lemon_voice]="rtc::e2ee::bench types::bench"
)
artifacts=$(cargo test --release --locked --workspace --no-run --message-format=json-render-diagnostics |
  jq -c 'select(.reason == "compiler-artifact" and .profile.test and .executable != null)')
declare -A binaries
for target in "${!filters[@]}"; do
  binaries[$target]=$(jq -er --arg t "$target" 'select(.target.name == $t and (.target.kind | index("bin") or index("lib"))) | .executable' <<<"$artifacts" | head -1)
done
digest=$(for target in "${!binaries[@]}"; do sha256sum "${binaries[$target]}"; done | sort | sha256sum | cut -d' ' -f1)

for ((i = 1; i <= repeats; i++)); do
  line=$(for target in "${!filters[@]}"; do
    # shellcheck disable=SC2086 # the filters are separate arguments
    "${binaries[$target]}" --ignored --nocapture --test-threads=1 ${filters[$target]}
  done | grep -o 'BENCH {.*}' | cut -c7- | jq -sc 'add')
  if [[ $(jq 'length' <<<"$line") != 7 ]]; then
    echo "run $i: failed ($line)" >&2
    exit 1
  fi
  jq -ce --arg digest "$digest" --arg revision "$revision" --argjson run "$i" \
    '. + {schema: 1, binary_sha256: $digest, revision: $revision, run: $run}' <<<"$line" >>"$out"
  echo "run $i: $(jq -r '"ready_10 \(.ready_10_ms) ms | ignored_10k \(.ignored_10k_ms) ms | messages_5k \(.messages_5k_ms) ms | e2ee_h264_1k \(.e2ee_h264_1k_ms) ms | e2ee_av1_1k \(.e2ee_av1_1k_ms) ms | track_sid_1m \(.track_sid_1m_ms) ms | sqlite_50 \(.sqlite_50_ms) ms"' <<<"$line")"
done
