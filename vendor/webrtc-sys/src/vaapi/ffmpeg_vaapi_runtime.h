/*
 * The system FFmpeg and the VA-API device the decoder and encoder share.
 *
 * libwebrtc.a bundles Chromium's FFmpeg (without any hwaccel) and exports its
 * av* symbols, so linking the system libavcodec would make the two copies
 * collide. Instead ffmpeg_vaapi_runtime.c dlopens libavcodec/libavutil with
 * RTLD_LOCAL and fills lk_ff with dlsym'd pointers. Only C files compiled
 * against the system FFmpeg headers include this header, and nothing may
 * reference an av* symbol by name.
 */

#ifndef LIVEKIT_FFMPEG_VAAPI_RUNTIME_H_
#define LIVEKIT_FFMPEG_VAAPI_RUNTIME_H_

#include <libavcodec/avcodec.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_vaapi.h>
#include <libavutil/log.h>
#include <libavutil/opt.h>
#include <va/va.h>
#include <va/va_drmcommon.h>
#include <va/va_vpp.h>

#include "ffmpeg_vaapi_surface.h"

/* Each member has the exact type of the FFmpeg/libva function it points to.
 * __typeof__ is unevaluated, so it does not reference the symbol. */
#define LK_FN(name) __typeof__(name)* name
struct lk_ffmpeg {
  LK_FN(avutil_version);
  LK_FN(av_version_info);
  LK_FN(av_log_set_level);
  LK_FN(av_buffer_ref);
  LK_FN(av_buffer_unref);
  LK_FN(av_frame_alloc);
  LK_FN(av_frame_free);
  LK_FN(av_frame_ref);
  LK_FN(av_frame_unref);
  LK_FN(av_frame_move_ref);
  LK_FN(av_hwdevice_ctx_create);
  LK_FN(av_hwframe_ctx_alloc);
  LK_FN(av_hwframe_ctx_init);
  LK_FN(av_hwframe_get_buffer);
  LK_FN(av_hwframe_transfer_data);
  LK_FN(av_opt_set);

  LK_FN(avcodec_version);
  LK_FN(avcodec_find_decoder_by_name);
  LK_FN(avcodec_find_encoder_by_name);
  LK_FN(avcodec_get_hw_config);
  LK_FN(avcodec_alloc_context3);
  LK_FN(avcodec_free_context);
  LK_FN(avcodec_open2);
  LK_FN(avcodec_send_packet);
  LK_FN(avcodec_receive_frame);
  LK_FN(avcodec_send_frame);
  LK_FN(avcodec_receive_packet);
  LK_FN(av_packet_alloc);
  LK_FN(av_packet_free);
  LK_FN(av_packet_unref);

  LK_FN(vaMaxNumProfiles);
  LK_FN(vaQueryConfigProfiles);
  LK_FN(vaMaxNumEntrypoints);
  LK_FN(vaQueryConfigEntrypoints);
  LK_FN(vaQueryVendorString);
  LK_FN(vaSyncSurface);
  LK_FN(vaExportSurfaceHandle);
  LK_FN(vaCreateConfig);
  LK_FN(vaDestroyConfig);
  LK_FN(vaCreateContext);
  LK_FN(vaDestroyContext);
  LK_FN(vaCreateSurfaces);
  LK_FN(vaDestroySurfaces);
  LK_FN(vaCreateBuffer);
  LK_FN(vaDestroyBuffer);
  LK_FN(vaBeginPicture);
  LK_FN(vaRenderPicture);
  LK_FN(vaEndPicture);
};
#undef LK_FN

/* Filled by lk_ffmpeg_device(); valid once it returned non-NULL. */
extern struct lk_ffmpeg lk_ff;

/* Loads FFmpeg and opens the first DRM render node with a VA-API driver that
 * decodes or encodes anything. Runs once; returns the device (owned here, for
 * the life of the process), or NULL when FFmpeg, libva or a VA-API device is
 * missing. */
AVBufferRef* lk_ffmpeg_device(void);

/* The VA display of lk_ffmpeg_device(). */
VADisplay lk_ffmpeg_display(void);

/* Whether `profile` has any of the `count` entrypoints on the device. */
int lk_va_has_entrypoint(VAProfile profile,
                         const VAEntrypoint* entrypoints,
                         int count);

/* Wraps `frame`, a VA surface of NV12, taking its reference. Exports it as
 * DMA-BUFs when `export` is set. Returns NULL if out of memory, leaving
 * `frame` as it was. */
lk_vaapi_surface* lk_vaapi_surface_wrap(AVFrame* frame, int export);

/* The surface's frame, for handing it to an encoder. */
const AVFrame* lk_vaapi_surface_frame(const lk_vaapi_surface* surface);

/* Whether the environment variable is set to anything but "" or "0". */
int lk_env_flag(const char* name);

#endif /* LIVEKIT_FFMPEG_VAAPI_RUNTIME_H_ */
