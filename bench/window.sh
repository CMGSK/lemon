#!/usr/bin/env bash
# Runs the window benchmark in a headless gamescope, once per setup, and
# appends each result to a JSON lines file. Needs the dev shell:
# `nix develop -c bench/window.sh`.
#
#   bench/window.sh [out.jsonl] [repeats] [ui=binary ...]
#
# Each `ui=binary` is a build of examples/window_bench to compare, such as
# `gpui-pre=/path/to/head/window_bench`. Today's tree is built and run as
# `gpui-fast` when none is given.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/bench/window.jsonl}
repeats=${2:-3}
[[ $repeats =~ ^[1-9][0-9]*$ ]] || { echo "repeats must be positive" >&2; exit 1; }
revision=$(git rev-parse HEAD)
if ! git diff --quiet HEAD; then revision+=-dirty; fi
if [[ -s $out ]]; then
  echo "Refusing to mix benchmark runs. Choose a fresh output file ($out exists)." >&2
  exit 1
fi
shift $(($# < 2 ? $# : 2))
builds=("$@")
if ((${#builds[@]} == 0)); then
  cargo build --release --offline --example window_bench
  builds=(gpui-fast=target/release/examples/window_bench)
fi
mkdir -p "$(dirname "$out")"

run() {
  local label=$1 binary=$2; shift 2
  local line digest
  digest=$(sha256sum "$binary" | cut -d' ' -f1)
  line=$(env "$@" timeout 180 gamescope --backend headless --expose-wayland \
    -W 1920 -H 1080 -w 1920 -h 1080 -r 60 -- env -u DISPLAY "$binary" |
    grep '^BENCH ' | cut -c7-)
  if [[ -z $line ]]; then
    echo "$label run $i: failed" >&2
    return 1
  fi
  jq -se 'length == 1 and (.[0].shown.fps | type == "number")' <<<"$line" >/dev/null
  jq -ce --arg digest "$digest" --arg revision "$revision" --arg label "$label" --argjson run "$i" '. + {schema: 2, binary_sha256: $digest, revision: $revision, label: $label, run: $run}' <<<"$line" >>"$out"
  echo "$label run $i: $(jq -r '"\(.shown.fps) fps, cpu \(.process.cpu_percent)%, main \(.main_thread_cpu_percent)%, rss \(.process.rss_mib) MiB"' <<<"$line")"
}

for ((i = 1; i <= repeats; i++)); do
  # Interleaves the builds so drift in the machine hits each the same.
  for height in 1080 1440; do
    for path in image hidden; do
      for build in "${builds[@]}"; do
        ui=${build%%=*}
        run "$ui $path ${height}p" "${build#*=}" \
          LEMON_BENCH_PATH=$path LEMON_BENCH_HEIGHT=$height \
          LEMON_BENCH_SECONDS=${LEMON_BENCH_SECONDS:-10}
      done
    done
  done
done
