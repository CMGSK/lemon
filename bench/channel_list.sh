#!/usr/bin/env bash
# Runs the ChannelList + VoiceMembers headless GPUI benchmark in release mode.
# `nix develop -c bench/channel_list.sh [out.jsonl] [repeats]`
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/bench/channel_list.jsonl}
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
  line=$("$binary" --ignored --nocapture components::channel_list::bench | grep '^BENCH ' | cut -c7-)
  if [[ -z $line ]]; then
    echo "run $i: failed" >&2
    exit 1
  fi
  jq -ce --arg digest "$digest" --arg revision "$revision" --argjson run "$i" \
    '. + {schema: 1, binary_sha256: $digest, revision: $revision, run: $run}' <<<"$line" >>"$out"
  echo "run $i: $(jq -r '"in_channel_30 \(.in_channel_30_us) us | render_300ch \(.render_300ch_ms) ms | cross_guild_60 \(.cross_guild_60_ms) ms (renders=\(.cross_guild_renders)) | speaking_60 \(.speaking_60_ms) ms (renders=\(.speaking_renders))"' <<<"$line")"
done
