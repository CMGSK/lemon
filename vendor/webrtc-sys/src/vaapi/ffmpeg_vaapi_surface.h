/*
 * NV12 frames left in video memory by the VA-API decoder or the capture
 * converter, shared by reference count. Plain C with no FFmpeg types, so
 * webrtc code can include it.
 */

#ifndef LIVEKIT_FFMPEG_VAAPI_SURFACE_H_
#define LIVEKIT_FFMPEG_VAAPI_SURFACE_H_

#include <stddef.h>
#include <stdint.h>

#include "ffmpeg_vaapi.h"

#ifdef __cplusplus
extern "C" {
#endif

/* One plane of an exported surface: a DMA-BUF and where the plane sits in it. */
typedef struct {
  int fd;
  uint32_t drm_format; /* DRM_FORMAT_R8 for luma, DRM_FORMAT_GR88 for chroma */
  uint64_t modifier;
  uint32_t offset;
  uint32_t pitch;
} lk_vaapi_plane;

/* An NV12 surface exported as DRM PRIME, for sampling it from another API. */
typedef struct {
  int width;
  int height;
  lk_vaapi_plane planes[2]; /* luma, then interleaved chroma */
} lk_vaapi_dmabuf;

/* An NV12 frame in video memory. Each reference is dropped with
 * lk_vaapi_surface_release; the last one returns the surface to its pool and
 * closes its DMA-BUFs. */
typedef struct lk_vaapi_surface lk_vaapi_surface;

void lk_vaapi_surface_size(const lk_vaapi_surface* surface,
                           int* width,
                           int* height);

/* The surface's planes as DMA-BUFs, owned by the surface. NULL when the
 * driver could not export them. */
const lk_vaapi_dmabuf* lk_vaapi_surface_dmabuf(const lk_vaapi_surface* surface);

/* The surface ID is usable only on its owning VA display. */
uint32_t lk_vaapi_surface_id(const lk_vaapi_surface* surface, void* display);

/* Copies the surface into system memory and hands its planes to `read`,
 * valid only during the call. Returns 0 if the copy failed. Any thread may
 * call it. */
int lk_vaapi_surface_read(lk_vaapi_surface* surface,
                          void (*read)(void* context, const lk_vaapi_frame* frame),
                          void* context);

/* Completed transfers of a VA surface to host memory. */
size_t lk_vaapi_surface_readbacks(void);

/* Drops a reference. */
void lk_vaapi_surface_release(lk_vaapi_surface* surface);

/* A new reference to the live surface whose luma DMA-BUF is `fd`, or NULL. */
lk_vaapi_surface* lk_vaapi_surface_find(int fd);

/* Copies the layout of the live surface whose luma DMA-BUF is `fd` into
 * *dmabuf. Returns 0 if no live surface has that fd. */
int lk_vaapi_dmabuf_find(int fd, lk_vaapi_dmabuf* dmabuf);

/* Live surfaces with DMA-BUFs, for lifecycle tests. */
size_t lk_vaapi_dmabuf_count(void);

#ifdef __cplusplus
}
#endif

#endif /* LIVEKIT_FFMPEG_VAAPI_SURFACE_H_ */
