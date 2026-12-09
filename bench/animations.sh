#!/usr/bin/env bash
# nix develop -c bench/animations.sh [output-directory] [repeats]
# Requires gamescope on PATH, like bench/window.sh. One fresh process per run.
set -euo pipefail
cd "$(dirname "$0")/.."
out=$(realpath -m "${1:-target/bench/animations}")
repeats=${2:-5}
mkdir -p "$out"
cargo build --offline --release --example animation_bench
bin="$PWD/target/release/examples/animation_bench"
fixtures=(large.gif large.webp small.gif)
for file in "${fixtures[@]}"; do
  size=800x600 rate=30 duration=5
  if [[ $file == small.gif ]]; then size=128x96 rate=15 duration=1; fi
  ffmpeg -y -hide_banner -loglevel error -f lavfi -i "testsrc2=size=$size:rate=$rate" -t "$duration" "$out/$file"
done
declare -A counts
for file in "${fixtures[@]}"; do
  counts[$file]=$("$bin" verify "$out/$file")
done
result=$(mktemp "$out/run-XXXXXXXX.jsonl")
echo "Writing $result"
for ((i=1; i<=repeats; i++)); do
  modes=(cached stream)
  if ((i % 2 == 0)); then modes=(stream cached); fi
  for file in "${fixtures[@]}"; do
    loops=2
    if [[ $file == small.gif ]]; then loops=5; fi
    for mode in "${modes[@]}"; do
      log="$out/${result##*/}-$i-$file-$mode.log"
      timeout 60 gamescope --backend headless --expose-wayland -W 1280 -H 720 -r 60 -- \
        env -u DISPLAY "$bin" "$mode" "$out/$file" "${counts[$file]}" "$loops" >"$log" 2>&1 || { cat "$log" >&2; exit 1; }
      sed -n 's/^BENCH //p' "$log" | jq -ces --arg mode "$mode" --arg file "$file" \
        --argjson run "$i" --argjson expected "$((counts[$file]*loops))" \
        'if length == 1 and .[0].painted == $expected then .[0]+{$mode,$file,$run} else error("incomplete playback") end' | tee -a "$result"
    done
  done
done
