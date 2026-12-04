#!/usr/bin/env bash
# Checks that ffmpeg_vaapi_decoder.c decodes H264, H265, VP9 and AV1 on the
# GPU. Needs clang, pkg-config with libavcodec/libavutil/libva and the ffmpeg
# CLI (all in lemon's `nix develop` shell). Like the webrtc build, the check
# binary only compiles against the FFmpeg headers and dlopens the libraries.
#
# usage: check.sh [width height frames]
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
width=${1:-1920}
height=${2:-1080}
frames=${3:-120}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

libdir=$(pkg-config --variable=libdir libavcodec)
clang -O2 -std=gnu11 -Wall -Wextra \
  $(pkg-config --cflags libavcodec libavutil libva) \
  -DLK_FFMPEG_LIBDIR="$libdir" \
  "$here/vaapi_decode_check.c" "$here/../ffmpeg_vaapi_decoder.c" \
  -ldl -lpthread -o "$work/check"

# No av* symbols may be referenced by name, or they would bind to the FFmpeg
# copy bundled in libwebrtc.a.
if nm -u "$work/check" | grep -E ' (av|avcodec|avutil)_'; then
  echo "check binary references FFmpeg symbols directly" >&2
  exit 1
fi

src="testsrc2=size=${width}x${height}:rate=30"
# SVT_LOG=1 keeps SVT-AV1 to errors only.
export SVT_LOG=1
encode() {
  ffmpeg -hide_banner -loglevel error -y -f lavfi -i "$src" -frames:v "$frames" \
    -pix_fmt yuv420p "$@"
}
# Real-time style streams: no B-frames, periodic keyframes.
encode -c:v libx264 -profile:v high -bf 0 -g 60 -bsf:v h264_metadata=aud=insert "$work/h264.h264"
encode -c:v libx265 -profile:v main -x265-params bframes=0:keyint=60:log-level=error \
  -bsf:v hevc_metadata=aud=insert "$work/h265.hevc"
encode -c:v libvpx-vp9 -profile:v 0 -deadline realtime -cpu-used 8 -g 60 "$work/vp9.ivf"
encode -c:v libsvtav1 -preset 12 -g 60 -svtav1-params fast-decode=1 "$work/av1.ivf"

status=0
for stream in h264:h264.h264 h265:h265.hevc vp9:vp9.ivf av1:av1.ivf; do
  codec=${stream%%:*}
  "$work/check" "$codec" "$work/${stream#*:}" "$width" "$height" "$frames" || status=1
done
exit $status
