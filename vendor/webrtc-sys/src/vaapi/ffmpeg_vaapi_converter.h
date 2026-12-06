/*
 * Converts captured RGB DMA-BUFs to NV12 on the GPU with VA-API video
 * processing, scaling them on the way. Plain C with no FFmpeg types, so
 * webrtc code can include it.
 */

#ifndef LIVEKIT_FFMPEG_VAAPI_CONVERTER_H_
#define LIVEKIT_FFMPEG_VAAPI_CONVERTER_H_

#include <stddef.h>
#include <stdint.h>

#include "ffmpeg_vaapi_surface.h"

#ifdef __cplusplus
extern "C" {
#endif

/* A captured frame in one DMA-BUF plane of 32-bit RGB. */
typedef struct {
  int width;
  int height;
  /* DRM_FORMAT_XRGB8888, ARGB8888, XBGR8888 or ABGR8888; alpha is ignored. */
  uint32_t drm_format;
  /* DRM_FORMAT_MOD_LINEAR, a vendor modifier, or DRM_FORMAT_MOD_INVALID when
   * the layout is implicit. */
  uint64_t modifier;
  int fd;
  uint32_t offset;
  uint32_t pitch;
} lk_vaapi_rgb_dmabuf;

typedef struct lk_vaapi_converter lk_vaapi_converter;

/* Loads FFmpeg, opens the VA-API device and returns whether it can convert
 * RGB to NV12. Runs once. Returns 0 when FFmpeg, libva or a VA-API device is
 * missing, or when LK_DISABLE_VAAPI_CAPTURE is set in the environment. */
int lk_vaapi_convert_probe(void);

/* Returns NULL if lk_vaapi_convert_probe() is 0 or VA-API fails. */
lk_vaapi_converter* lk_vaapi_converter_create(void);
/* Surfaces the converter returned stay valid until released. */
void lk_vaapi_converter_destroy(lk_vaapi_converter* converter);

/* Converts `frame` to NV12 of `width` x `height`, BT.601 limited range as
 * libyuv's ARGBToI420. Returns once the GPU has read `frame`, so its buffer
 * may be reused. The caller owns a reference to the surface, which has
 * DMA-BUFs. Returns NULL if the import or the conversion failed. */
lk_vaapi_surface* lk_vaapi_converter_convert(lk_vaapi_converter* converter,
                                             const lk_vaapi_rgb_dmabuf* frame,
                                             int width,
                                             int height);

/* Open converters, for lifecycle tests. */
size_t lk_vaapi_converter_count(void);

#ifdef __cplusplus
}
#endif

#endif /* LIVEKIT_FFMPEG_VAAPI_CONVERTER_H_ */
