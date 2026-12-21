#!/usr/bin/env bash
# Runs the audio DSP, PlaybackMixer, Speaking, and routing benchmark in release mode.
# `nix develop -c bench/denoise_mixer.sh [out.jsonl] [repeats]`
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/bench/denoise_mixer.jsonl}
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
  line=$("$binary" --ignored --nocapture audio::denoise::bench | grep '^BENCH ' | cut -c7-)
  if [[ -z $line ]]; then
    echo "run $i: failed" >&2
    exit 1
  fi
  jq -ce --arg digest "$digest" --arg revision "$revision" --argjson run "$i" \
    '. + {schema: 1, binary_sha256: $digest, revision: $revision, run: $run}' <<<"$line" >>"$out"
  echo "run $i: $(jq -r '"stft_10k \(.stft_10k_ms) ms | gain_50k \(.gain_50k_ms) ms | mixer_10spk \(.mixer_10spk_ms) ms | speaking_50k \(.speaking_50k_ms) ms | routing_5k \(.routing_5k_ms) ms | dpdf_speech \(.dpdf_speech_200_ms) ms | dpdf_silence \(.dpdf_silence_200_ms) ms"' <<<"$line")"
done
