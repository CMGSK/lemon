/*
 * VA-API decoding through a dlopened system FFmpeg. See the header for why
 * FFmpeg is only reached through dlsym'd pointers: this file must be compiled
 * against the system FFmpeg headers, never Chromium's, and nothing here may
 * reference an av* symbol by name.
 */

#define _GNU_SOURCE
#include "ffmpeg_vaapi_decoder.h"

#include <dlfcn.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <libavcodec/avcodec.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_vaapi.h>
#include <libavutil/log.h>
#include <va/va.h>

#define STR2(x) #x
#define STR(x) STR2(x)

/* Each member has the exact type of the FFmpeg/libva function it points to.
 * __typeof__ is unevaluated, so it does not reference the symbol. */
#define FN(name) __typeof__(name)* name
static struct {
  FN(avutil_version);
  FN(av_version_info);
  FN(av_log_set_level);
  FN(av_buffer_ref);
  FN(av_buffer_unref);
  FN(av_frame_alloc);
  FN(av_frame_free);
  FN(av_frame_unref);
  FN(av_hwdevice_ctx_create);
  FN(av_hwframe_transfer_data);

  FN(avcodec_version);
  FN(avcodec_find_decoder_by_name);
  FN(avcodec_get_hw_config);
  FN(avcodec_alloc_context3);
  FN(avcodec_free_context);
  FN(avcodec_open2);
  FN(avcodec_send_packet);
  FN(avcodec_receive_frame);
  FN(av_packet_alloc);
  FN(av_packet_free);

  FN(vaMaxNumProfiles);
  FN(vaQueryConfigProfiles);
  FN(vaMaxNumEntrypoints);
  FN(vaQueryConfigEntrypoints);
  FN(vaQueryVendorString);
} ff;
#undef FN

static pthread_once_t probe_once = PTHREAD_ONCE_INIT;
static unsigned probed_profiles;
static AVBufferRef* hw_device;
static char description[256];

static void* open_library(const char* name, int major) {
  char soname[64];
  snprintf(soname, sizeof soname, "lib%s.so.%d", name, major);

  /* The binary does not export the bundled FFmpeg today, so RTLD_LOCAL is
   * enough to keep the two copies apart. If a future link does export it,
   * make the system copy bind to itself first. */
  int flags = RTLD_NOW | RTLD_LOCAL;
#ifdef RTLD_DEEPBIND
  if (dlsym(RTLD_DEFAULT, "avcodec_send_packet"))
    flags |= RTLD_DEEPBIND;
#endif

  void* handle = dlopen(soname, flags);
#ifdef LK_FFMPEG_LIBDIR
  if (!handle) {
    /* On NixOS the libraries are not on the default search path; fall back
     * to the directory pkg-config reported at build time. */
    char path[1024];
    snprintf(path, sizeof path, "%s/%s", STR(LK_FFMPEG_LIBDIR), soname);
    handle = dlopen(path, flags);
  }
#endif
  if (!handle)
    fprintf(stderr, "[vaapi] VA-API decoding unavailable: %s\n", dlerror());
  return handle;
}

#define LOAD(handle, name)                                              \
  do {                                                                  \
    *(void**)&ff.name = dlsym(handle, #name);                           \
    if (!ff.name) {                                                     \
      fprintf(stderr, "[vaapi] VA-API decoding unavailable: missing %s\n", \
              #name);                                                   \
      return 0;                                                         \
    }                                                                   \
  } while (0)

static int load_ffmpeg(void) {
  void* avutil = open_library("avutil", LIBAVUTIL_VERSION_MAJOR);
  if (!avutil)
    return 0;
  void* avcodec = open_library("avcodec", LIBAVCODEC_VERSION_MAJOR);
  if (!avcodec)
    return 0;

  LOAD(avutil, avutil_version);
  LOAD(avutil, av_version_info);
  LOAD(avutil, av_log_set_level);
  LOAD(avutil, av_buffer_ref);
  LOAD(avutil, av_buffer_unref);
  LOAD(avutil, av_frame_alloc);
  LOAD(avutil, av_frame_free);
  LOAD(avutil, av_frame_unref);
  LOAD(avutil, av_hwdevice_ctx_create);
  LOAD(avutil, av_hwframe_transfer_data);

  LOAD(avcodec, avcodec_version);
  LOAD(avcodec, avcodec_find_decoder_by_name);
  LOAD(avcodec, avcodec_get_hw_config);
  LOAD(avcodec, avcodec_alloc_context3);
  LOAD(avcodec, avcodec_free_context);
  LOAD(avcodec, avcodec_open2);
  LOAD(avcodec, avcodec_send_packet);
  LOAD(avcodec, avcodec_receive_frame);
  LOAD(avcodec, av_packet_alloc);
  LOAD(avcodec, av_packet_free);

  /* libva is a dependency of a VA-API enabled libavutil, so dlsym on the
   * libavutil handle finds it without opening libva separately. */
  LOAD(avutil, vaMaxNumProfiles);
  LOAD(avutil, vaQueryConfigProfiles);
  LOAD(avutil, vaMaxNumEntrypoints);
  LOAD(avutil, vaQueryConfigEntrypoints);
  LOAD(avutil, vaQueryVendorString);

  if (ff.avutil_version() >> 16 != LIBAVUTIL_VERSION_MAJOR ||
      ff.avcodec_version() >> 16 != LIBAVCODEC_VERSION_MAJOR) {
    fprintf(stderr, "[vaapi] VA-API decoding unavailable: FFmpeg ABI mismatch\n");
    return 0;
  }
  return 1;
}

static int has_vld(VADisplay display, VAProfile profile) {
  int max = ff.vaMaxNumEntrypoints(display);
  if (max <= 0)
    return 0;
  VAEntrypoint* entrypoints = calloc((size_t)max, sizeof *entrypoints);
  int count = 0;
  int found = 0;
  if (entrypoints &&
      ff.vaQueryConfigEntrypoints(display, profile, entrypoints, &count) ==
          VA_STATUS_SUCCESS) {
    for (int i = 0; i < count; i++)
      found |= entrypoints[i] == VAEntrypointVLD;
  }
  free(entrypoints);
  return found;
}

static unsigned query_va_profiles(VADisplay display) {
  static const struct {
    VAProfile va;
    unsigned bit;
  } map[] = {
      {VAProfileH264ConstrainedBaseline, LK_VAAPI_H264_CONSTRAINED_BASELINE},
      {VAProfileH264Main, LK_VAAPI_H264_MAIN},
      {VAProfileH264High, LK_VAAPI_H264_HIGH},
      {VAProfileHEVCMain, LK_VAAPI_H265_MAIN},
      {VAProfileVP9Profile0, LK_VAAPI_VP9_PROFILE0},
      {VAProfileAV1Profile0, LK_VAAPI_AV1_PROFILE0},
  };

  int max = ff.vaMaxNumProfiles(display);
  if (max <= 0)
    return 0;
  VAProfile* profiles = calloc((size_t)max, sizeof *profiles);
  int count = 0;
  unsigned result = 0;
  if (profiles && ff.vaQueryConfigProfiles(display, profiles, &count) ==
                      VA_STATUS_SUCCESS) {
    for (size_t m = 0; m < sizeof map / sizeof map[0]; m++) {
      for (int i = 0; i < count; i++) {
        if (profiles[i] == map[m].va && has_vld(display, map[m].va))
          result |= map[m].bit;
      }
    }
  }
  free(profiles);
  return result;
}

static const char* decoder_name(lk_vaapi_codec codec) {
  switch (codec) {
    case LK_VAAPI_CODEC_H264:
      return "h264";
    case LK_VAAPI_CODEC_H265:
      return "hevc";
    case LK_VAAPI_CODEC_VP9:
      return "vp9";
    case LK_VAAPI_CODEC_AV1:
      /* By name: avcodec_find_decoder(AV_CODEC_ID_AV1) may return libdav1d,
       * which has no hwaccel. */
      return "av1";
  }
  return NULL;
}

static unsigned codec_profiles(lk_vaapi_codec codec) {
  switch (codec) {
    case LK_VAAPI_CODEC_H264:
      return LK_VAAPI_H264_CONSTRAINED_BASELINE | LK_VAAPI_H264_MAIN |
             LK_VAAPI_H264_HIGH;
    case LK_VAAPI_CODEC_H265:
      return LK_VAAPI_H265_MAIN;
    case LK_VAAPI_CODEC_VP9:
      return LK_VAAPI_VP9_PROFILE0;
    case LK_VAAPI_CODEC_AV1:
      return LK_VAAPI_AV1_PROFILE0;
  }
  return 0;
}

/* The FFmpeg decoder exists and has a VA-API hwaccel. */
static int ffmpeg_has_vaapi(lk_vaapi_codec codec) {
  const AVCodec* decoder = ff.avcodec_find_decoder_by_name(decoder_name(codec));
  if (!decoder)
    return 0;
  for (int i = 0;; i++) {
    const AVCodecHWConfig* config = ff.avcodec_get_hw_config(decoder, i);
    if (!config)
      return 0;
    if (config->device_type == AV_HWDEVICE_TYPE_VAAPI &&
        (config->methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX) &&
        config->pix_fmt == AV_PIX_FMT_VAAPI)
      return 1;
  }
}

static void probe(void) {
  const char* disabled = getenv("LK_DISABLE_VAAPI_DECODER");
  if (disabled && *disabled && strcmp(disabled, "0") != 0) {
    fprintf(stderr, "[vaapi] VA-API decoding disabled by LK_DISABLE_VAAPI_DECODER\n");
    return;
  }
  if (!load_ffmpeg())
    return;

  ff.av_log_set_level(AV_LOG_ERROR);

  unsigned ffmpeg_profiles = 0;
  for (int codec = LK_VAAPI_CODEC_H264; codec <= LK_VAAPI_CODEC_AV1; codec++) {
    if (ffmpeg_has_vaapi((lk_vaapi_codec)codec))
      ffmpeg_profiles |= codec_profiles((lk_vaapi_codec)codec);
  }

  /* Open DRM render nodes directly: with no device FFmpeg tries X11 first,
   * which would tie decoding to the X (or Xwayland) server. Take the first
   * GPU that decodes anything. */
  for (int minor = 128; minor < 192; minor++) {
    char node[32];
    snprintf(node, sizeof node, "/dev/dri/renderD%d", minor);
    if (access(node, R_OK | W_OK) != 0)
      continue;
    AVBufferRef* device_ref = NULL;
    if (ff.av_hwdevice_ctx_create(&device_ref, AV_HWDEVICE_TYPE_VAAPI, node,
                                  NULL, 0) < 0)
      continue;

    AVHWDeviceContext* device = (AVHWDeviceContext*)device_ref->data;
    VADisplay display = ((AVVAAPIDeviceContext*)device->hwctx)->display;
    unsigned profiles = query_va_profiles(display) & ffmpeg_profiles;
    if (!profiles) {
      ff.av_buffer_unref(&device_ref);
      continue;
    }

    const char* vendor = ff.vaQueryVendorString(display);
    snprintf(description, sizeof description, "FFmpeg %s, %s, %s",
             ff.av_version_info(), node, vendor ? vendor : "unknown VA driver");
    hw_device = device_ref;
    probed_profiles = profiles;
    return;
  }
  fprintf(stderr,
          "[vaapi] VA-API decoding unavailable: no VA-API device decodes "
          "H264, H265, VP9 or AV1\n");
}

unsigned lk_vaapi_probe(void) {
  pthread_once(&probe_once, probe);
  return probed_profiles;
}

const char* lk_vaapi_description(void) {
  return description;
}

struct lk_vaapi_decoder {
  AVCodecContext* context;
  AVPacket* packet;
  AVFrame* hw_frame;
  AVFrame* sw_frame;
  /* get_format found no usable VA-API format. */
  int hwaccel_failed;
};

static enum AVPixelFormat get_format(AVCodecContext* context,
                                     const enum AVPixelFormat* formats) {
  for (const enum AVPixelFormat* f = formats; *f != AV_PIX_FMT_NONE; f++) {
    if (*f == AV_PIX_FMT_VAAPI)
      return *f;
  }
  /* FFmpeg drops VAAPI from the list when its hwaccel fails to initialise
   * (e.g. an unsupported profile). Refuse the software formats so the caller
   * switches to its own software decoder instead. */
  ((lk_vaapi_decoder*)context->opaque)->hwaccel_failed = 1;
  return AV_PIX_FMT_NONE;
}

lk_vaapi_decoder* lk_vaapi_decoder_create(lk_vaapi_codec codec) {
  if (!(lk_vaapi_probe() & codec_profiles(codec)))
    return NULL;

  const AVCodec* av_codec = ff.avcodec_find_decoder_by_name(decoder_name(codec));
  lk_vaapi_decoder* decoder = calloc(1, sizeof *decoder);
  if (!av_codec || !decoder)
    goto fail;

  decoder->context = ff.avcodec_alloc_context3(av_codec);
  decoder->packet = ff.av_packet_alloc();
  decoder->hw_frame = ff.av_frame_alloc();
  decoder->sw_frame = ff.av_frame_alloc();
  if (!decoder->context || !decoder->packet || !decoder->hw_frame ||
      !decoder->sw_frame)
    goto fail;

  AVCodecContext* context = decoder->context;
  context->opaque = decoder;
  context->get_format = get_format;
  context->hw_device_ctx = ff.av_buffer_ref(hw_device);
  if (!context->hw_device_ctx)
    goto fail;
  /* Real-time video: output every frame as soon as it is decoded. */
  context->flags |= AV_CODEC_FLAG_LOW_DELAY;
  context->thread_count = 1;

  if (ff.avcodec_open2(context, av_codec, NULL) < 0)
    goto fail;
  return decoder;

fail:
  lk_vaapi_decoder_destroy(decoder);
  return NULL;
}

void lk_vaapi_decoder_destroy(lk_vaapi_decoder* decoder) {
  if (!decoder)
    return;
  ff.av_frame_free(&decoder->sw_frame);
  ff.av_frame_free(&decoder->hw_frame);
  ff.av_packet_free(&decoder->packet);
  ff.avcodec_free_context(&decoder->context);
  free(decoder);
}

lk_vaapi_status lk_vaapi_decoder_send(lk_vaapi_decoder* decoder,
                                      const uint8_t* data,
                                      size_t size,
                                      int64_t pts) {
  if (size > INT32_MAX)
    return LK_VAAPI_ERROR;
  /* A packet without a buffer reference: avcodec_send_packet copies it into
   * a padded buffer of its own. */
  AVPacket* packet = decoder->packet;
  packet->data = (uint8_t*)data;
  packet->size = (int)size;
  packet->pts = pts;
  packet->dts = pts;
  int ret = ff.avcodec_send_packet(decoder->context, packet);
  packet->data = NULL;
  packet->size = 0;

  if (decoder->hwaccel_failed)
    return LK_VAAPI_FATAL;
  return ret < 0 ? LK_VAAPI_ERROR : LK_VAAPI_OK;
}

lk_vaapi_status lk_vaapi_decoder_receive(lk_vaapi_decoder* decoder,
                                         lk_vaapi_frame* frame) {
  ff.av_frame_unref(decoder->hw_frame);
  ff.av_frame_unref(decoder->sw_frame);

  int ret = ff.avcodec_receive_frame(decoder->context, decoder->hw_frame);
  if (decoder->hwaccel_failed)
    return LK_VAAPI_FATAL;
  if (ret == AVERROR(EAGAIN) || ret == AVERROR_EOF)
    return LK_VAAPI_AGAIN;
  if (ret < 0)
    return LK_VAAPI_ERROR;

  /* Anything but a VA surface means FFmpeg decoded in software. */
  if (decoder->hw_frame->format != AV_PIX_FMT_VAAPI)
    return LK_VAAPI_FATAL;

  decoder->sw_frame->format = AV_PIX_FMT_NV12;
  if (ff.av_hwframe_transfer_data(decoder->sw_frame, decoder->hw_frame, 0) < 0) {
    /* Not NV12, e.g. a 10-bit stream that needs P010. */
    return LK_VAAPI_FATAL;
  }

  frame->width = decoder->hw_frame->width;
  frame->height = decoder->hw_frame->height;
  frame->y = decoder->sw_frame->data[0];
  frame->stride_y = decoder->sw_frame->linesize[0];
  frame->uv = decoder->sw_frame->data[1];
  frame->stride_uv = decoder->sw_frame->linesize[1];
  frame->pts = decoder->hw_frame->pts;
  return LK_VAAPI_OK;
}
