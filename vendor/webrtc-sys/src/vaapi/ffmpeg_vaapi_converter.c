/*
 * RGB to NV12 on the GPU: imports a captured DMA-BUF as a VA surface and runs
 * one video processing pass into a surface from an FFmpeg pool, which the
 * encoder takes as it is. Nothing here may reference an av* symbol by name.
 */

#define _GNU_SOURCE
#include "ffmpeg_vaapi_converter.h"

#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "ffmpeg_vaapi_runtime.h"

#define LK_FOURCC(a, b, c, d) \
  ((uint32_t)(a) | ((uint32_t)(b) << 8) | ((uint32_t)(c) << 16) | ((uint32_t)(d) << 24))

static pthread_once_t probe_once = PTHREAD_ONCE_INIT;
static int probed;

static size_t open_converters;

static void probe(void) {
  if (lk_env_flag("LK_DISABLE_VAAPI_CAPTURE")) {
    fprintf(stderr,
            "[vaapi] VA-API capture conversion disabled by "
            "LK_DISABLE_VAAPI_CAPTURE\n");
    return;
  }
  if (!lk_ffmpeg_device())
    return;
  static const VAEntrypoint video_proc[] = {VAEntrypointVideoProc};
  probed = lk_va_has_entrypoint(VAProfileNone, video_proc, 1);
}

int lk_vaapi_convert_probe(void) {
  pthread_once(&probe_once, probe);
  return probed;
}

struct lk_vaapi_converter {
  VADisplay display;
  VAConfigID config;
  VAContextID context;
  /* The NV12 pool converted frames come from, for one output size. */
  AVBufferRef* frames;
  int width;
  int height;
  AVFrame* output;
};

/* The VA fourcc of a DRM format: DRM names the bits of a little-endian word,
 * VA the bytes in memory. */
static uint32_t va_fourcc(uint32_t drm_format) {
  switch (drm_format) {
    case LK_FOURCC('X', 'R', '2', '4'):
      return VA_FOURCC_BGRX;
    case LK_FOURCC('A', 'R', '2', '4'):
      return VA_FOURCC_BGRA;
    case LK_FOURCC('X', 'B', '2', '4'):
      return VA_FOURCC_RGBX;
    case LK_FOURCC('A', 'B', '2', '4'):
      return VA_FOURCC_RGBA;
  }
  return 0;
}

lk_vaapi_converter* lk_vaapi_converter_create(void) {
  if (!lk_vaapi_convert_probe())
    return NULL;
  lk_vaapi_converter* converter = calloc(1, sizeof *converter);
  if (!converter)
    return NULL;
  converter->display = lk_ffmpeg_display();
  converter->config = VA_INVALID_ID;
  converter->context = VA_INVALID_ID;
  converter->output = lk_ff.av_frame_alloc();
  if (!converter->output ||
      lk_ff.vaCreateConfig(converter->display, VAProfileNone,
                           VAEntrypointVideoProc, NULL, 0,
                           &converter->config) != VA_STATUS_SUCCESS) {
    lk_ff.av_frame_free(&converter->output);
    free(converter);
    return NULL;
  }
  __atomic_add_fetch(&open_converters, 1, __ATOMIC_RELAXED);
  return converter;
}

static void close_output(lk_vaapi_converter* converter) {
  if (converter->context != VA_INVALID_ID)
    lk_ff.vaDestroyContext(converter->display, converter->context);
  converter->context = VA_INVALID_ID;
  /* Surfaces still out keep the pool alive through their own references. */
  lk_ff.av_buffer_unref(&converter->frames);
  converter->width = 0;
  converter->height = 0;
}

void lk_vaapi_converter_destroy(lk_vaapi_converter* converter) {
  if (!converter)
    return;
  close_output(converter);
  lk_ff.vaDestroyConfig(converter->display, converter->config);
  lk_ff.av_frame_free(&converter->output);
  free(converter);
  __atomic_sub_fetch(&open_converters, 1, __ATOMIC_RELAXED);
}

/* A pool of NV12 surfaces of the output size, and a processing context
 * that renders into it. */
static int open_output(lk_vaapi_converter* converter, int width, int height) {
  if (converter->frames && converter->width == width &&
      converter->height == height)
    return 1;
  close_output(converter);

  AVBufferRef* frames_ref = lk_ff.av_hwframe_ctx_alloc(lk_ffmpeg_device());
  if (!frames_ref)
    return 0;
  AVHWFramesContext* frames = (AVHWFramesContext*)frames_ref->data;
  frames->format = AV_PIX_FMT_VAAPI;
  frames->sw_format = AV_PIX_FMT_NV12;
  frames->width = width;
  frames->height = height;
  /* A dynamic pool: a surface is out while the encoder holds its frame. */
  frames->initial_pool_size = 0;
  if (lk_ff.av_hwframe_ctx_init(frames_ref) < 0) {
    lk_ff.av_buffer_unref(&frames_ref);
    return 0;
  }
  if (lk_ff.vaCreateContext(converter->display, converter->config, width,
                            height, VA_PROGRESSIVE, NULL, 0,
                            &converter->context) != VA_STATUS_SUCCESS) {
    converter->context = VA_INVALID_ID;
    lk_ff.av_buffer_unref(&frames_ref);
    return 0;
  }
  converter->frames = frames_ref;
  converter->width = width;
  converter->height = height;
  return 1;
}

static VASurfaceID import_rgb(VADisplay display,
                              const lk_vaapi_rgb_dmabuf* frame) {
  uint32_t fourcc = va_fourcc(frame->drm_format);
  if (!fourcc)
    return VA_INVALID_ID;
  off_t size = lseek(frame->fd, 0, SEEK_END);

  VADRMPRIMESurfaceDescriptor desc;
  memset(&desc, 0, sizeof desc);
  desc.fourcc = fourcc;
  desc.width = (uint32_t)frame->width;
  desc.height = (uint32_t)frame->height;
  desc.num_objects = 1;
  desc.objects[0].fd = frame->fd;
  desc.objects[0].size = size > 0 ? (uint32_t)size : 0;
  desc.objects[0].drm_format_modifier = frame->modifier;
  desc.num_layers = 1;
  desc.layers[0].drm_format = frame->drm_format;
  desc.layers[0].num_planes = 1;
  desc.layers[0].object_index[0] = 0;
  desc.layers[0].offset[0] = frame->offset;
  desc.layers[0].pitch[0] = frame->pitch;

  VASurfaceAttrib attribs[2];
  memset(attribs, 0, sizeof attribs);
  attribs[0].type = VASurfaceAttribMemoryType;
  attribs[0].flags = VA_SURFACE_ATTRIB_SETTABLE;
  attribs[0].value.type = VAGenericValueTypeInteger;
  attribs[0].value.value.i = VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2;
  attribs[1].type = VASurfaceAttribExternalBufferDescriptor;
  attribs[1].flags = VA_SURFACE_ATTRIB_SETTABLE;
  attribs[1].value.type = VAGenericValueTypePointer;
  attribs[1].value.value.p = &desc;

  VASurfaceID surface = VA_INVALID_ID;
  if (lk_ff.vaCreateSurfaces(display, VA_RT_FORMAT_RGB32, desc.width,
                             desc.height, &surface, 1, attribs,
                             2) != VA_STATUS_SUCCESS)
    return VA_INVALID_ID;
  return surface;
}

/* One processing pass from `input` into `output`: scale, and convert to
 * BT.601 limited range, the matrix the receivers and libyuv assume. */
static int process(lk_vaapi_converter* converter,
                   VASurfaceID input,
                   VASurfaceID output) {
  VAProcPipelineParameterBuffer params;
  memset(&params, 0, sizeof params);
  params.surface = input;
  /* Mesa maps between the input and output primaries and transfer; naming
   * the input BT.601 too leaves only the matrix, as libyuv applies it. */
  params.surface_color_standard = VAProcColorStandardBT601;
  params.output_background_color = 0xff000000;
  params.output_color_standard = VAProcColorStandardBT601;
  params.filter_flags = VA_FILTER_SCALING_HQ;
  params.input_color_properties.color_range = VA_SOURCE_RANGE_FULL;
  params.output_color_properties.color_range = VA_SOURCE_RANGE_REDUCED;

  VADisplay display = converter->display;
  VABufferID buffer = VA_INVALID_ID;
  if (lk_ff.vaCreateBuffer(display, converter->context,
                           VAProcPipelineParameterBufferType, sizeof params, 1,
                           &params, &buffer) != VA_STATUS_SUCCESS)
    return 0;
  int ok = lk_ff.vaBeginPicture(display, converter->context, output) ==
           VA_STATUS_SUCCESS;
  if (ok) {
    ok = lk_ff.vaRenderPicture(display, converter->context, &buffer, 1) ==
         VA_STATUS_SUCCESS;
    /* Ends the picture even after a failed render, so the context is free
     * for the next one. */
    ok = lk_ff.vaEndPicture(display, converter->context) == VA_STATUS_SUCCESS &&
         ok;
  }
  lk_ff.vaDestroyBuffer(display, buffer);
  /* The capturer reuses the input as soon as this returns. */
  return ok && lk_ff.vaSyncSurface(display, output) == VA_STATUS_SUCCESS;
}

lk_vaapi_surface* lk_vaapi_converter_convert(lk_vaapi_converter* converter,
                                             const lk_vaapi_rgb_dmabuf* frame,
                                             int width,
                                             int height) {
  if (width < 1 || height < 1 || frame->width < 1 || frame->height < 1 ||
      !open_output(converter, width, height))
    return NULL;

  VASurfaceID input = import_rgb(converter->display, frame);
  if (input == VA_INVALID_ID) {
    static int warned;
    if (!__atomic_exchange_n(&warned, 1, __ATOMIC_RELAXED)) {
      fprintf(stderr,
              "[vaapi] cannot import captured DMA-BUFs (format %.4s, "
              "modifier %#llx)\n",
              (const char*)&frame->drm_format,
              (unsigned long long)frame->modifier);
    }
    return NULL;
  }

  AVFrame* output = converter->output;
  lk_vaapi_surface* surface = NULL;
  if (lk_ff.av_hwframe_get_buffer(converter->frames, output, 0) >= 0 &&
      process(converter, input, (VASurfaceID)(uintptr_t)output->data[3]))
    surface = lk_vaapi_surface_wrap(output, 1);
  lk_ff.av_frame_unref(output);
  lk_ff.vaDestroySurfaces(converter->display, &input, 1);
  if (surface && !lk_vaapi_surface_dmabuf(surface)) {
    lk_vaapi_surface_release(surface);
    surface = NULL;
  }
  return surface;
}

size_t lk_vaapi_converter_count(void) {
  return __atomic_load_n(&open_converters, __ATOMIC_RELAXED);
}
