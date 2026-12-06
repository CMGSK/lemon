#!/usr/bin/env bash
# Runs the screen share pipeline benchmark once per setup and appends each
# result to a JSON lines file. Needs the dev shell: `nix develop -c bench/codecs.sh`.
#
#   bench/codecs.sh [out.jsonl] [repeats]
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/bench/codecs.jsonl}
repeats=${2:-3}
mkdir -p "$(dirname "$out")"
cargo test --release --offline --bins --no-run 2>/dev/null

run() {
  local label=$1; shift
  # Picks up where an earlier run into the same file stopped.
  local have=0 i line
  if [[ -s $out ]]; then
    have=$(jq -s --arg label "$label" "map(select(.label == \$label)) | length" "$out")
  fi
  for ((i = have + 1; i <= repeats; i++)); do
    line=$(env "$@" cargo test --release --offline --bins -- --ignored --nocapture \
      live_tests::bench 2>/dev/null | grep '^BENCH ' | cut -c7-) || true
    if [[ -z $line ]]; then
      echo "$label run $i: failed" >&2
      continue
    fi
    jq -c --arg label "$label" --argjson run "$i" '. + {label: $label, run: $run}' <<<"$line" >>"$out"
    echo "$label run $i: $(jq -r '"\(.shown_fps) fps, encode \(.encode.ms_per_frame) ms, decode \(.decode.ms_per_frame) ms, cpu \(.process.cpu_percent)%"' <<<"$line")"
  done
}

for height in 1080 1440; do
  common=(LEMON_BENCH_HEIGHT=$height LEMON_BENCH_SECONDS=${LEMON_BENCH_SECONDS:-10})
  # What each encoder costs, decoded on the GPU into DMA-BUFs.
  run "h264 gpu-enc gpu-dec ${height}p" "${common[@]}" LEMON_BENCH_ENCODER=h264-gpu
  run "h264 cpu-enc gpu-dec ${height}p" "${common[@]}" LEMON_BENCH_ENCODER=h264-cpu
  run "av1 gpu-enc gpu-dec ${height}p" "${common[@]}" LEMON_BENCH_ENCODER=av1
  run "av1 cpu-enc gpu-dec ${height}p" "${common[@]}" LEMON_BENCH_ENCODER=av1 LK_DISABLE_VAAPI_ENCODER=1
  # What each decoder costs, encoded on the GPU.
  for codec in h264-gpu av1; do
    name=${codec%-gpu}
    run "$name gpu-enc gpu-dec-readback ${height}p" "${common[@]}" LEMON_BENCH_ENCODER=$codec LK_VAAPI_NO_DMABUF=1
    run "$name gpu-enc cpu-dec ${height}p" "${common[@]}" LEMON_BENCH_ENCODER=$codec LK_DISABLE_VAAPI_DECODER=1
  done
done
