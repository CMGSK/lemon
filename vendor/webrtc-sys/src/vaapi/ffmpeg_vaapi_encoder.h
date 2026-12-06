/*
 * VA-API video encoding through the system FFmpeg (see
 * ffmpeg_vaapi_runtime.h). Plain C with no FFmpeg types, so webrtc code can
 * include it.
 */

#ifndef LIVEKIT_FFMPEG_VAAPI_ENCODER_H_
#define LIVEKIT_FFMPEG_VAAPI_ENCODER_H_

#include <stddef.h>
#include <stdint.h>

#include "ffmpeg_vaapi.h"
#include "ffmpeg_vaapi_surface.h"

#ifdef __cplusplus
extern "C" {
#endif

/* Loads FFmpeg, opens the VA-API device and returns the codecs both the GPU
 * and FFmpeg can encode, as bits (1u << lk_vaapi_codec). Only VP9 and AV1 are
 * considered; H264 has an encoder of its own. Runs once. Returns 0 when FFmpeg,
 * libva or a VA-API device is missing, or when LK_DISABLE_VAAPI_ENCODER is set
 * in the environment. */
unsigned lk_vaapi_encode_probe(void);

typedef struct {
  int width;
  int height;
  int framerate;
  /* Average and peak bitrate in bits per second. */
  int64_t bitrate;
} lk_vaapi_encoder_config;

typedef struct {
  const uint8_t* data;
  size_t size;
  int64_t pts;
  int keyframe;
} lk_vaapi_packet;

typedef struct lk_vaapi_encoder lk_vaapi_encoder;

/* Opens a low-latency encoder: no B-frames, one frame in flight, keyframes
 * only on request. Returns NULL if the codec is not in lk_vaapi_encode_probe()
 * or the encoder cannot be opened. */
lk_vaapi_encoder* lk_vaapi_encoder_create(lk_vaapi_codec codec,
                                          const lk_vaapi_encoder_config* config);
void lk_vaapi_encoder_destroy(lk_vaapi_encoder* encoder);

/* Uploads an NV12 frame of the configured size and queues it for encoding,
 * as a keyframe when `keyframe` is set. */
lk_vaapi_status lk_vaapi_encoder_send(lk_vaapi_encoder* encoder,
                                      const lk_vaapi_frame* frame,
                                      int64_t pts,
                                      int keyframe);

/* Queues a surface already in video memory for encoding, with no copy. The
 * encoder takes its own reference, so the caller may release `surface` as
 * soon as this returns. */
lk_vaapi_status lk_vaapi_encoder_send_surface(lk_vaapi_encoder* encoder,
                                              const lk_vaapi_surface* surface,
                                              int64_t pts,
                                              int keyframe);

/* Fetches the next encoded frame. On LK_VAAPI_OK, `packet` stays valid until
 * the next call or until the encoder is destroyed. */
lk_vaapi_status lk_vaapi_encoder_receive(lk_vaapi_encoder* encoder,
                                         lk_vaapi_packet* packet);

/* Open encoders, for lifecycle tests. */
size_t lk_vaapi_encoder_count(void);

#ifdef __cplusplus
}
#endif

#endif /* LIVEKIT_FFMPEG_VAAPI_ENCODER_H_ */
