/*
 * Types shared by the VA-API decoder and encoder, which run on the system
 * FFmpeg (see ffmpeg_vaapi_runtime.h). Plain C with no FFmpeg types, so
 * webrtc code can include it.
 */

#ifndef LIVEKIT_FFMPEG_VAAPI_H_
#define LIVEKIT_FFMPEG_VAAPI_H_

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef enum {
  LK_VAAPI_CODEC_H264 = 0,
  LK_VAAPI_CODEC_H265 = 1,
  LK_VAAPI_CODEC_VP9 = 2,
  LK_VAAPI_CODEC_AV1 = 3,
} lk_vaapi_codec;

typedef enum {
  LK_VAAPI_OK = 0,
  /* Nothing to return yet; send more data. */
  LK_VAAPI_AGAIN = 1,
  /* This frame or access unit failed; a keyframe should fix it. */
  LK_VAAPI_ERROR = -1,
  /* VA-API cannot handle this stream at all (hwaccel init failed, unexpected
   * output format, ...); switch to a software codec. */
  LK_VAAPI_FATAL = -2,
} lk_vaapi_status;

/* An NV12 frame in system memory. */
typedef struct {
  int width;
  int height;
  const uint8_t* y;
  int stride_y;
  const uint8_t* uv; /* interleaved chroma */
  int stride_uv;
} lk_vaapi_frame;

/* Human-readable "FFmpeg <version>, <device>, <VA driver vendor string>",
 * valid once lk_vaapi_probe() or lk_vaapi_encode_probe() returned non-zero. */
const char* lk_vaapi_description(void);

#ifdef __cplusplus
}
#endif

#endif /* LIVEKIT_FFMPEG_VAAPI_H_ */
