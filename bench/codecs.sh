#!/usr/bin/env bash
# Runs the screen share pipeline benchmark once per setup and appends each
# result to a JSON lines file. Needs the dev shell: `nix develop -c bench/codecs.sh`.
#
#   bench/codecs.sh [out.jsonl] [repeats]
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/bench/codecs.jsonl}
repeats=${2:-3}
[[ $repeats =~ ^[1-9][0-9]*$ ]] || { echo "repeats must be positive" >&2; exit 1; }
revision=$(git rev-parse HEAD)
if ! git diff --quiet HEAD; then revision+=-dirty; fi
if [[ -s $out ]]; then
  echo "Refusing to mix benchmark runs. Choose a fresh output file ($out exists)." >&2
  exit 1
fi
mkdir -p "$(dirname "$out")"
binary=$(cargo test --release --locked --offline -p lemon-voice --lib --no-run --message-format=json-render-diagnostics |
  jq -er 'select(.reason == "compiler-artifact" and .target.name == "lemon_voice" and .profile.test and .executable != null) | .executable')
digest=$(sha256sum "$binary" | cut -d' ' -f1)

run() {
  local label=$1; shift
  local line
  local i
  for ((i = 1; i <= repeats; i++)); do
    line=$(env "$@" timeout 180 "$binary" --ignored --nocapture \
      live_tests::bench | grep '^BENCH ' | cut -c7-)
    if [[ -z $line ]]; then
      echo "$label run $i: failed" >&2
      return 1
    fi
    if ! jq -se --arg label "$label" '
      length == 1 and (.[0] |
        .shown_fps > 0 and .encode.fps > 0 and .decode.samples > 0 and
        (.decode.decode_ms | type == "number") and
        (.decode.dmabuf | type == "boolean") and
        ((.encode.implementation | test("^(NVENC|VAAPI) ")) == ($label | contains("gpu-enc"))) and
        (.decode.hardware == ($label | contains("gpu-dec"))) and
        (($label | contains("readback") | not) or (.decode.dmabuf == false))
      )' <<<"$line" >/dev/null; then
      echo "$label run $i: unavailable backend or invalid sample: $line" >&2
      return 1
    fi
    jq -ce --arg digest "$digest" --arg revision "$revision" --arg label "$label" --argjson run "$i" '. + {schema: 2, binary_sha256: $digest, revision: $revision, label: $label, run: $run}' <<<"$line" >>"$out"
    echo "$label run $i: $(jq -r '"\(.shown_fps) fps, encode \(.encode.ms_per_frame) ms, decode \(.decode.decode_ms) ms, cpu \(.process.cpu_percent)%"' <<<"$line")"
  done
}

for height in 1080 1440; do
  common=(LEMON_BENCH_HEIGHT=$height LEMON_BENCH_SECONDS=${LEMON_BENCH_SECONDS:-10})
  # What each encoder costs, decoded on the GPU with the observed output memory recorded.
  run "h264 gpu-enc gpu-dec ${height}p" "${common[@]}" LEMON_BENCH_ENCODER=h264-gpu
  run "h264 cpu-enc gpu-dec ${height}p" "${common[@]}" LEMON_BENCH_ENCODER=h264-cpu
  run "av1 gpu-enc gpu-dec ${height}p" "${common[@]}" LEMON_BENCH_ENCODER=av1
  run "av1 cpu-enc gpu-dec ${height}p" "${common[@]}" LEMON_BENCH_ENCODER=av1 LK_DISABLE_VAAPI_ENCODER=1 LK_DISABLE_NVENC=1
  # What each decoder costs, encoded on the GPU.
  for codec in h264-gpu av1; do
    name=${codec%-gpu}
    run "$name gpu-enc gpu-dec-readback ${height}p" "${common[@]}" LEMON_BENCH_ENCODER=$codec LK_VAAPI_NO_DMABUF=1
    run "$name gpu-enc cpu-dec ${height}p" "${common[@]}" LEMON_BENCH_ENCODER=$codec LK_DISABLE_VAAPI_DECODER=1 LK_DISABLE_NVDEC=1
  done
done
