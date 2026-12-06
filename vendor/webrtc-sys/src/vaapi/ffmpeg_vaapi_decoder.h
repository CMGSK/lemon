/*
 * VA-API video decoding through the system FFmpeg (see
 * ffmpeg_vaapi_runtime.h). Plain C with no FFmpeg types, so webrtc code can
 * include it.
 */

#ifndef LIVEKIT_FFMPEG_VAAPI_DECODER_H_
#define LIVEKIT_FFMPEG_VAAPI_DECODER_H_

#include <stddef.h>
#include <stdint.h>

#include "ffmpeg_vaapi.h"
#include "ffmpeg_vaapi_surface.h"

#ifdef __cplusplus
extern "C" {
#endif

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

typedef struct lk_vaapi_decoder lk_vaapi_decoder;

/* Returns NULL if lk_vaapi_probe() is 0 or the decoder cannot be opened. */
lk_vaapi_decoder* lk_vaapi_decoder_create(lk_vaapi_codec codec);
/* Surfaces the decoder returned stay valid until released. */
void lk_vaapi_decoder_destroy(lk_vaapi_decoder* decoder);

/* Feeds one complete access unit / temporal unit. */
lk_vaapi_status lk_vaapi_decoder_send(lk_vaapi_decoder* decoder,
                                      const uint8_t* data,
                                      size_t size,
                                      int64_t pts);

/* Fetches the next decoded frame, left in video memory. On LK_VAAPI_OK the
 * caller owns a reference to *surface. Its DMA-BUFs are missing when
 * LK_VAAPI_NO_DMABUF is set. */
lk_vaapi_status lk_vaapi_decoder_receive(lk_vaapi_decoder* decoder,
                                         lk_vaapi_surface** surface,
                                         int64_t* pts);

#ifdef __cplusplus
}
#endif

#endif /* LIVEKIT_FFMPEG_VAAPI_DECODER_H_ */
