/*
 * VA-API video decoding through the system FFmpeg.
 *
 * libwebrtc.a bundles Chromium's FFmpeg (without any hwaccel) and exports its
 * av* symbols, so linking the system libavcodec would make the two copies
 * collide. Instead ffmpeg_vaapi_decoder.c dlopens libavcodec/libavutil with
 * RTLD_LOCAL and calls them through a dlsym'd function table. This header is
 * plain C with no FFmpeg types so webrtc code can include it without pulling
 * in either copy of the FFmpeg headers.
 */

#ifndef LIVEKIT_FFMPEG_VAAPI_DECODER_H_
#define LIVEKIT_FFMPEG_VAAPI_DECODER_H_

#include <stddef.h>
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

/* Bits of lk_vaapi_probe(): which VA-API decode profiles the GPU has. */
enum {
  LK_VAAPI_H264_CONSTRAINED_BASELINE = 1u << 0,
  LK_VAAPI_H264_MAIN = 1u << 1,
  LK_VAAPI_H264_HIGH = 1u << 2,
  LK_VAAPI_H265_MAIN = 1u << 3,
  LK_VAAPI_VP9_PROFILE0 = 1u << 4,
  LK_VAAPI_AV1_PROFILE0 = 1u << 5,
};

/* Loads FFmpeg, opens the VA-API device and returns the LK_VAAPI_* profiles
 * that both the GPU and FFmpeg can decode. Runs once; later calls return the
 * cached result. Returns 0 when FFmpeg, libva or a VA-API device is missing,
 * or when LK_DISABLE_VAAPI_DECODER is set in the environment. */
unsigned lk_vaapi_probe(void);

/* Human-readable "FFmpeg <version>, <VA driver vendor string>", valid after a
 * non-zero lk_vaapi_probe(). */
const char* lk_vaapi_description(void);

typedef struct lk_vaapi_decoder lk_vaapi_decoder;

typedef enum {
  LK_VAAPI_OK = 0,
  /* No frame available yet; send more data. */
  LK_VAAPI_AGAIN = 1,
  /* The bitstream could not be decoded; a keyframe should fix it. */
  LK_VAAPI_ERROR = -1,
  /* VA-API cannot decode this stream at all (hwaccel init failed, unexpected
   * output format, ...); switch to a software decoder. */
  LK_VAAPI_FATAL = -2,
} lk_vaapi_status;

typedef struct {
  int width;
  int height;
  const uint8_t* y;
  int stride_y;
  const uint8_t* uv; /* interleaved NV12 chroma */
  int stride_uv;
  int64_t pts;
} lk_vaapi_frame;

/* Returns NULL if lk_vaapi_probe() is 0 or the decoder cannot be opened. */
lk_vaapi_decoder* lk_vaapi_decoder_create(lk_vaapi_codec codec);
void lk_vaapi_decoder_destroy(lk_vaapi_decoder* decoder);

/* Feeds one complete access unit / temporal unit. */
lk_vaapi_status lk_vaapi_decoder_send(lk_vaapi_decoder* decoder,
                                      const uint8_t* data,
                                      size_t size,
                                      int64_t pts);

/* Fetches the next decoded frame, copied from the GPU into NV12 system
 * memory. The planes stay valid until the next receive or destroy. */
lk_vaapi_status lk_vaapi_decoder_receive(lk_vaapi_decoder* decoder,
                                         lk_vaapi_frame* frame);

#ifdef __cplusplus
}
#endif

#endif /* LIVEKIT_FFMPEG_VAAPI_DECODER_H_ */
