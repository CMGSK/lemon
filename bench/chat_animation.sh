#!/usr/bin/env bash
# Measures an animated attachment in the real chat view: the app in a
# headless gamescope, against a local server, with 40 text messages and one
# GIF or WebP that plays while the pointer is over it. Needs the dev shell:
# `nix develop -c bench/chat_animation.sh`.
#
#   bench/chat_animation.sh [out.jsonl] [repeats] [label=test-binary ...]
#
# Each `label=test-binary` is a build to compare, the test binary
# `cargo test --release --no-run --bin lemon` prints, such as
# `head=/path/to/lemon-0123abcd`. Today's tree is built and run as `head` when
# none is given. Appends one JSON line per run, a failed run included, then
# prints the median and range of each case.
set -euo pipefail
cd "$(dirname "$0")/.."
work=target/bench/chat_animation
out=${1:-$work/runs.jsonl}
repeats=${2:-5}
shift $(($# < 2 ? $# : 2))
builds=("$@")
if ((${#builds[@]} == 0)); then
  binary=$(cargo test --release --offline --bin lemon --no-run --message-format=json 2>/dev/null |
    jq -r 'select(.profile.test == true and .executable != null) | .executable')
  builds=("head=$binary")
fi
mkdir -p "$work" "$(dirname "$out")"

for file in large.gif large.webp small.gif; do
  size=800x600 rate=30 duration=5
  if [[ $file == small.gif ]]; then size=128x96 rate=15 duration=1; fi
  [[ -s $work/$file ]] || ffmpeg -y -hide_banner -loglevel error -f lavfi \
    -i "testsrc2=size=$size:rate=$rate" -t "$duration" "$work/$file"
done

# The pointer over each fixture, and over the text above large.gif for idle.
cases=(large.gif:image large.webp:image small.gif:image large.gif:text)
test=components::chat::live_tests::animation_bench::chat_animation

run() {
  local label=$1 binary=$2 case=$3 hz=$4 i=$5
  local file=${case%%:*} pointer=${case#*:} home line redraws
  home=$(mktemp -d "$PWD/$work/home-XXXXXX")
  # WAYLAND_DEBUG logs every request; the commits of the busiest surface
  # between the test's two markers are the frames the window presented.
  timeout 120 gamescope --backend headless --expose-wayland \
    -W 1920 -H 1080 -w 1920 -h 1080 -r "$hz" -- \
    env -u DISPLAY WAYLAND_DEBUG=client XDG_CACHE_HOME="$home/cache" \
    XDG_CONFIG_HOME="$home/config" LEMON_BENCH_FILE="$PWD/$work/$file" \
    LEMON_BENCH_POINTER="$pointer" LEMON_BENCH_SECONDS="${LEMON_BENCH_SECONDS:-10}" \
    "$binary" --ignored --exact "$test" --nocapture >"$home/out" 2>"$home/err" || true
  line=$(sed -n 's/^BENCH //p' "$home/out")
  local tag=(--arg label "$label" --arg case "$file $pointer" --argjson refresh_hz "$hz" --argjson run "$i")
  if [[ -n $line ]]; then
    redraws=$(sed -n '/^BENCH_WINDOW start/,/^BENCH_WINDOW end/p' "$home/err" |
      grep -ao 'wl_surface#[0-9]*\.commit' | sort | uniq -c | sort -rn | awk 'NR == 1 { print $1 } END { if (NR == 0) print 0 }')
    line=$(jq -c "${tag[@]}" --argjson commits "$redraws" \
      '. + {$label, $case, $refresh_hz, $run, redraws_per_second: ($commits / .seconds)}' <<<"$line")
    # An image the chat gave no player to plays inside GPUI, where the test
    # cannot see it: it played if the window redrew as often as it has frames.
    if jq -e '.pointer == "image" and (.player | not) and .redraws_per_second < 0.8 * .animation.fps' <<<"$line" >/dev/null; then
      line=$(jq -c '{label, case, refresh_hz, run, error: "no player, and \(.redraws_per_second | floor) redraws/s for \(.animation.fps | floor) fps: did not play"}' <<<"$line")
    fi
  else
    line=$(jq -nc "${tag[@]}" --arg error "$(cat "$home/err" "$home/out" | grep -av '^\[' |
      grep -aE 'panicked|Err. value|timed out' | tail -2)" '{$label, $case, $refresh_hz, $run, $error}')
  fi
  echo "$line" >>"$out"
  jq -r '"\(.label) \(.case) \(.refresh_hz) Hz run \(.run): " + if .error then "failed: \(.error)" else
    "cpu \(.process.cpu_percent | floor)%, main \(.main_thread_cpu_percent | floor)%, \(.redraws_per_second | floor) redraws/s" end' <<<"$line"
  rm -rf "$home"
}

for ((i = 1; i <= repeats; i++)); do
  # Alternates the order of cases and refresh rates from one round to the
  # next, and interleaves the builds, so drift in the machine hits all alike.
  order=("${cases[@]}") rates=(60 144)
  if ((i % 2 == 0)); then
    order=("${cases[3]}" "${cases[2]}" "${cases[1]}" "${cases[0]}") rates=(144 60)
  fi
  for hz in "${rates[@]}"; do
    for case in "${order[@]}"; do
      for build in "${builds[@]}"; do
        run "${build%%=*}" "${build#*=}" "$case" "$hz" "$i"
      done
    done
  done
done

echo
jq -rs '
  def median: sort | if length % 2 == 1 then .[length / 2 | floor] else (.[length / 2 - 1] + .[length / 2]) / 2 end;
  def cell(f): if length == 0 then "-" else map(f) | "\(median * 10 | round / 10) (\(min * 10 | round / 10)-\(max * 10 | round / 10))" end;
  ["build", "case", "Hz", "n", "failed", "cpu %", "main %", "redraws/s", "peak rss MiB", "vram MiB"],
  (group_by([.label, .case, .refresh_hz])[] | map(select(.error == null)) as $ok |
    [.[0].label, (.[0].case | sub(" "; "/")), .[0].refresh_hz, ($ok | length), (length - ($ok | length)),
     ($ok | cell(.process.cpu_percent)), ($ok | cell(.main_thread_cpu_percent)),
     ($ok | cell(.redraws_per_second)), ($ok | cell(.process.peak_rss_mib)), ($ok | cell(.process.vram_mib))])
  | @tsv' "$out" | column -t -s $'\t'
