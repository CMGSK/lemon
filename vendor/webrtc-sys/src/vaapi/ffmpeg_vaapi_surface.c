/*
 * NV12 VA surfaces shared by reference count, with their DMA-BUF exports.
 * Nothing here may reference an av* symbol by name.
 */

#define _GNU_SOURCE
#include "ffmpeg_vaapi_surface.h"

#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "ffmpeg_vaapi_runtime.h"

struct lk_vaapi_surface {
  /* Holds the VA surface out of its pool until the last reference drops. */
  AVFrame* frame;
  int refs;
  int has_dmabuf;
  lk_vaapi_dmabuf dmabuf;
  /* The fds of the exported objects, which the planes share. */
  int fds[4];
  int fd_count;
  /* Next live surface with DMA-BUFs; guarded by live_mutex. */
  lk_vaapi_surface* next;
};

#define LK_FOURCC(a, b, c, d) \
  ((uint32_t)(a) | ((uint32_t)(b) << 8) | ((uint32_t)(c) << 16) | ((uint32_t)(d) << 24))
#define LK_DRM_FORMAT_R8 LK_FOURCC('R', '8', ' ', ' ')
#define LK_DRM_FORMAT_GR88 LK_FOURCC('G', 'R', '8', '8')

/* Surfaces with DMA-BUFs, so an fd can be mapped back to the surface and the
 * layout an fd alone does not carry. */
static pthread_mutex_t live_mutex = PTHREAD_MUTEX_INITIALIZER;
static lk_vaapi_surface* live_surfaces;
static size_t live_count;

static VADisplay frame_display(const AVFrame* frame) {
  AVHWFramesContext* frames = (AVHWFramesContext*)frame->hw_frames_ctx->data;
  return ((AVVAAPIDeviceContext*)frames->device_ctx->hwctx)->display;
}

/* Exports the surface as one DMA-BUF plane per layer. Leaves the surface
 * without DMA-BUFs if the driver cannot, or lays it out other than NV12. */
static void export_dmabuf(lk_vaapi_surface* surface) {
  VADisplay display = frame_display(surface->frame);
  VASurfaceID id = (VASurfaceID)(uintptr_t)surface->frame->data[3];
  /* The importer reads the planes as soon as it has them. */
  if (lk_ff.vaSyncSurface(display, id) != VA_STATUS_SUCCESS)
    return;
  VADRMPRIMESurfaceDescriptor desc;
  memset(&desc, 0, sizeof desc);
  if (lk_ff.vaExportSurfaceHandle(
          display, id, VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2,
          VA_EXPORT_SURFACE_READ_ONLY | VA_EXPORT_SURFACE_SEPARATE_LAYERS,
          &desc) != VA_STATUS_SUCCESS)
    return;

  surface->fd_count = 0;
  for (uint32_t i = 0; i < desc.num_objects && i < 4; i++)
    surface->fds[surface->fd_count++] = desc.objects[i].fd;

  static const uint32_t formats[2] = {LK_DRM_FORMAT_R8, LK_DRM_FORMAT_GR88};
  int usable = desc.num_objects <= 4 && desc.num_layers == 2;
  for (uint32_t i = 0; usable && i < 2; i++) {
    uint32_t object = desc.layers[i].object_index[0];
    usable = desc.layers[i].drm_format == formats[i] &&
             desc.layers[i].num_planes == 1 && object < desc.num_objects;
    if (!usable)
      break;
    surface->dmabuf.planes[i] = (lk_vaapi_plane){
        .fd = desc.objects[object].fd,
        .drm_format = formats[i],
        .modifier = desc.objects[object].drm_format_modifier,
        .offset = desc.layers[i].offset[0],
        .pitch = desc.layers[i].pitch[0],
    };
  }
  if (!usable) {
    static int warned;
    if (!__atomic_exchange_n(&warned, 1, __ATOMIC_RELAXED)) {
      fprintf(stderr,
              "[vaapi] surfaces are not NV12 DMA-BUFs (%u objects, %u "
              "layers); copying them to system memory\n",
              desc.num_objects, desc.num_layers);
    }
    for (int i = 0; i < surface->fd_count; i++)
      close(surface->fds[i]);
    surface->fd_count = 0;
    return;
  }
  surface->dmabuf.width = surface->frame->width;
  surface->dmabuf.height = surface->frame->height;
  surface->has_dmabuf = 1;

  pthread_mutex_lock(&live_mutex);
  surface->next = live_surfaces;
  live_surfaces = surface;
  live_count++;
  pthread_mutex_unlock(&live_mutex);
}

lk_vaapi_surface* lk_vaapi_surface_wrap(AVFrame* frame, int export) {
  lk_vaapi_surface* surface = calloc(1, sizeof *surface);
  if (!surface)
    return NULL;
  surface->frame = lk_ff.av_frame_alloc();
  if (!surface->frame) {
    free(surface);
    return NULL;
  }
  lk_ff.av_frame_move_ref(surface->frame, frame);
  surface->refs = 1;
  if (export)
    export_dmabuf(surface);
  return surface;
}

uint32_t lk_vaapi_surface_id(const lk_vaapi_surface* surface, void* display) {
  return frame_display(surface->frame) == display
      ? (VASurfaceID)(uintptr_t)surface->frame->data[3]
      : VA_INVALID_SURFACE;
}

const AVFrame* lk_vaapi_surface_frame(const lk_vaapi_surface* surface) {
  return surface->frame;
}

void lk_vaapi_surface_size(const lk_vaapi_surface* surface,
                           int* width,
                           int* height) {
  *width = surface->frame->width;
  *height = surface->frame->height;
}

const lk_vaapi_dmabuf* lk_vaapi_surface_dmabuf(const lk_vaapi_surface* surface) {
  return surface->has_dmabuf ? &surface->dmabuf : NULL;
}

static size_t readbacks;

size_t lk_vaapi_surface_readbacks(void) {
  return __atomic_load_n(&readbacks, __ATOMIC_RELAXED);
}

int lk_vaapi_surface_read(lk_vaapi_surface* surface,
                          void (*read)(void* context, const lk_vaapi_frame* frame),
                          void* context) {
  AVFrame* sw_frame = lk_ff.av_frame_alloc();
  if (!sw_frame)
    return 0;
  sw_frame->format = AV_PIX_FMT_NV12;
  int ok = lk_ff.av_hwframe_transfer_data(sw_frame, surface->frame, 0) >= 0;
  if (ok) {
    __atomic_add_fetch(&readbacks, 1, __ATOMIC_RELAXED);
    lk_vaapi_frame frame = {
        .width = surface->frame->width,
        .height = surface->frame->height,
        .y = sw_frame->data[0],
        .stride_y = sw_frame->linesize[0],
        .uv = sw_frame->data[1],
        .stride_uv = sw_frame->linesize[1],
    };
    read(context, &frame);
  }
  lk_ff.av_frame_free(&sw_frame);
  return ok;
}

void lk_vaapi_surface_release(lk_vaapi_surface* surface) {
  if (!surface)
    return;
  /* Unlinks under the lock, so lk_vaapi_surface_find never takes a
   * reference to a surface on its way out. */
  pthread_mutex_lock(&live_mutex);
  int last = --surface->refs == 0;
  if (last && surface->has_dmabuf) {
    for (lk_vaapi_surface** link = &live_surfaces; *link; link = &(*link)->next) {
      if (*link == surface) {
        *link = surface->next;
        live_count--;
        break;
      }
    }
  }
  pthread_mutex_unlock(&live_mutex);
  if (!last)
    return;
  for (int i = 0; i < surface->fd_count; i++)
    close(surface->fds[i]);
  lk_ff.av_frame_free(&surface->frame);
  free(surface);
}

static lk_vaapi_surface* find_locked(int fd) {
  for (lk_vaapi_surface* surface = live_surfaces; surface; surface = surface->next) {
    if (surface->dmabuf.planes[0].fd == fd)
      return surface;
  }
  return NULL;
}

lk_vaapi_surface* lk_vaapi_surface_find(int fd) {
  pthread_mutex_lock(&live_mutex);
  lk_vaapi_surface* surface = find_locked(fd);
  if (surface)
    surface->refs++;
  pthread_mutex_unlock(&live_mutex);
  return surface;
}

int lk_vaapi_dmabuf_find(int fd, lk_vaapi_dmabuf* dmabuf) {
  pthread_mutex_lock(&live_mutex);
  lk_vaapi_surface* surface = find_locked(fd);
  if (surface)
    *dmabuf = surface->dmabuf;
  pthread_mutex_unlock(&live_mutex);
  return surface != NULL;
}

size_t lk_vaapi_dmabuf_count(void) {
  pthread_mutex_lock(&live_mutex);
  size_t count = live_count;
  pthread_mutex_unlock(&live_mutex);
  return count;
}
