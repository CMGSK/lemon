/*
 * Loads the system FFmpeg and opens the VA-API device. See the header for why
 * FFmpeg is only reached through dlsym'd pointers.
 */

#define _GNU_SOURCE
#include "ffmpeg_vaapi_runtime.h"

#include <dlfcn.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "ffmpeg_vaapi.h"

#define STR2(x) #x
#define STR(x) STR2(x)

struct lk_ffmpeg lk_ff;

static pthread_once_t device_once = PTHREAD_ONCE_INIT;
static AVBufferRef* device;
static VADisplay display;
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
    fprintf(stderr, "[vaapi] VA-API video unavailable: %s\n", dlerror());
  return handle;
}

#define LOAD(handle, name)                                                \
  do {                                                                    \
    *(void**)&lk_ff.name = dlsym(handle, #name);                          \
    if (!lk_ff.name) {                                                    \
      fprintf(stderr, "[vaapi] VA-API video unavailable: missing %s\n",   \
              #name);                                                     \
      return 0;                                                           \
    }                                                                     \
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
  LOAD(avutil, av_frame_ref);
  LOAD(avutil, av_frame_unref);
  LOAD(avutil, av_frame_move_ref);
  LOAD(avutil, av_hwdevice_ctx_create);
  LOAD(avutil, av_hwframe_ctx_alloc);
  LOAD(avutil, av_hwframe_ctx_init);
  LOAD(avutil, av_hwframe_get_buffer);
  LOAD(avutil, av_hwframe_transfer_data);
  LOAD(avutil, av_opt_set);

  LOAD(avcodec, avcodec_version);
  LOAD(avcodec, avcodec_find_decoder_by_name);
  LOAD(avcodec, avcodec_find_encoder_by_name);
  LOAD(avcodec, avcodec_get_hw_config);
  LOAD(avcodec, avcodec_alloc_context3);
  LOAD(avcodec, avcodec_free_context);
  LOAD(avcodec, avcodec_open2);
  LOAD(avcodec, avcodec_send_packet);
  LOAD(avcodec, avcodec_receive_frame);
  LOAD(avcodec, avcodec_send_frame);
  LOAD(avcodec, avcodec_receive_packet);
  LOAD(avcodec, av_packet_alloc);
  LOAD(avcodec, av_packet_free);
  LOAD(avcodec, av_packet_unref);

  /* libva is a dependency of a VA-API enabled libavutil, so dlsym on the
   * libavutil handle finds it without opening libva separately. */
  LOAD(avutil, vaMaxNumProfiles);
  LOAD(avutil, vaQueryConfigProfiles);
  LOAD(avutil, vaMaxNumEntrypoints);
  LOAD(avutil, vaQueryConfigEntrypoints);
  LOAD(avutil, vaQueryVendorString);
  LOAD(avutil, vaSyncSurface);
  LOAD(avutil, vaExportSurfaceHandle);
  LOAD(avutil, vaCreateConfig);
  LOAD(avutil, vaDestroyConfig);
  LOAD(avutil, vaCreateContext);
  LOAD(avutil, vaDestroyContext);
  LOAD(avutil, vaCreateSurfaces);
  LOAD(avutil, vaDestroySurfaces);
  LOAD(avutil, vaCreateBuffer);
  LOAD(avutil, vaDestroyBuffer);
  LOAD(avutil, vaBeginPicture);
  LOAD(avutil, vaRenderPicture);
  LOAD(avutil, vaEndPicture);

  if (lk_ff.avutil_version() >> 16 != LIBAVUTIL_VERSION_MAJOR ||
      lk_ff.avcodec_version() >> 16 != LIBAVCODEC_VERSION_MAJOR) {
    fprintf(stderr, "[vaapi] VA-API video unavailable: FFmpeg ABI mismatch\n");
    return 0;
  }
  return 1;
}

static int has_profiles(VADisplay va) {
  int max = lk_ff.vaMaxNumProfiles(va);
  if (max <= 0)
    return 0;
  VAProfile* profiles = calloc((size_t)max, sizeof *profiles);
  int count = 0;
  int ok = profiles &&
           lk_ff.vaQueryConfigProfiles(va, profiles, &count) ==
               VA_STATUS_SUCCESS &&
           count > 0;
  free(profiles);
  return ok;
}

static void open_device(void) {
  if (!load_ffmpeg())
    return;
  lk_ff.av_log_set_level(AV_LOG_ERROR);

  /* Open DRM render nodes directly: with no device FFmpeg tries X11 first,
   * which would tie video to the X (or Xwayland) server. */
  for (int minor = 128; minor < 192; minor++) {
    char node[32];
    snprintf(node, sizeof node, "/dev/dri/renderD%d", minor);
    if (access(node, R_OK | W_OK) != 0)
      continue;
    AVBufferRef* device_ref = NULL;
    if (lk_ff.av_hwdevice_ctx_create(&device_ref, AV_HWDEVICE_TYPE_VAAPI, node,
                                     NULL, 0) < 0)
      continue;

    AVHWDeviceContext* context = (AVHWDeviceContext*)device_ref->data;
    VADisplay va = ((AVVAAPIDeviceContext*)context->hwctx)->display;
    if (!has_profiles(va)) {
      lk_ff.av_buffer_unref(&device_ref);
      continue;
    }

    const char* vendor = lk_ff.vaQueryVendorString(va);
    snprintf(description, sizeof description, "FFmpeg %s, %s, %s",
             lk_ff.av_version_info(), node,
             vendor ? vendor : "unknown VA driver");
    device = device_ref;
    display = va;
    return;
  }
  fprintf(stderr, "[vaapi] VA-API video unavailable: no VA-API device\n");
}

AVBufferRef* lk_ffmpeg_device(void) {
  pthread_once(&device_once, open_device);
  return device;
}

VADisplay lk_ffmpeg_display(void) {
  return lk_ffmpeg_device() ? display : NULL;
}

int lk_va_has_entrypoint(VAProfile profile,
                         const VAEntrypoint* wanted,
                         int wanted_count) {
  VADisplay va = lk_ffmpeg_display();
  if (!va)
    return 0;
  int max = lk_ff.vaMaxNumEntrypoints(va);
  if (max <= 0)
    return 0;
  VAEntrypoint* entrypoints = calloc((size_t)max, sizeof *entrypoints);
  int count = 0;
  int found = 0;
  if (entrypoints &&
      lk_ff.vaQueryConfigEntrypoints(va, profile, entrypoints, &count) ==
          VA_STATUS_SUCCESS) {
    for (int i = 0; i < count; i++) {
      for (int w = 0; w < wanted_count; w++)
        found |= entrypoints[i] == wanted[w];
    }
  }
  free(entrypoints);
  return found;
}

int lk_env_flag(const char* name) {
  const char* value = getenv(name);
  return value && *value && strcmp(value, "0") != 0;
}

const char* lk_vaapi_description(void) {
  return description;
}
