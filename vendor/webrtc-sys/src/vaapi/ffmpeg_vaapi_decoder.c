/*
 * VA-API decoding through the system FFmpeg, which ffmpeg_vaapi_runtime.c
 * loads. Nothing here may reference an av* symbol by name.
 */

#define _GNU_SOURCE
#include "ffmpeg_vaapi_decoder.h"

#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>

#include "ffmpeg_vaapi_runtime.h"

static pthread_once_t probe_once = PTHREAD_ONCE_INIT;
static unsigned probed_profiles;

static unsigned query_va_profiles(void) {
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
  static const VAEntrypoint vld = VAEntrypointVLD;

  unsigned result = 0;
  for (size_t m = 0; m < sizeof map / sizeof map[0]; m++) {
    if (lk_va_has_entrypoint(map[m].va, &vld, 1))
      result |= map[m].bit;
  }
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
  const AVCodec* decoder = lk_ff.avcodec_find_decoder_by_name(decoder_name(codec));
  if (!decoder)
    return 0;
  for (int i = 0;; i++) {
    const AVCodecHWConfig* config = lk_ff.avcodec_get_hw_config(decoder, i);
    if (!config)
      return 0;
    if (config->device_type == AV_HWDEVICE_TYPE_VAAPI &&
        (config->methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX) &&
        config->pix_fmt == AV_PIX_FMT_VAAPI)
      return 1;
  }
}

static void probe(void) {
  if (lk_env_flag("LK_DISABLE_VAAPI_DECODER")) {
    fprintf(stderr, "[vaapi] VA-API decoding disabled by LK_DISABLE_VAAPI_DECODER\n");
    return;
  }
  if (!lk_ffmpeg_device())
    return;

  unsigned ffmpeg_profiles = 0;
  for (int codec = LK_VAAPI_CODEC_H264; codec <= LK_VAAPI_CODEC_AV1; codec++) {
    if (ffmpeg_has_vaapi((lk_vaapi_codec)codec))
      ffmpeg_profiles |= codec_profiles((lk_vaapi_codec)codec);
  }
  probed_profiles = query_va_profiles() & ffmpeg_profiles;
  if (!probed_profiles) {
    fprintf(stderr,
            "[vaapi] VA-API decoding unavailable: the VA-API device decodes "
            "none of H264, H265, VP9 or AV1\n");
  }
}

unsigned lk_vaapi_probe(void) {
  pthread_once(&probe_once, probe);
  return probed_profiles;
}

struct lk_vaapi_decoder {
  AVCodecContext* context;
  AVPacket* packet;
  AVFrame* hw_frame;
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

  const AVCodec* av_codec = lk_ff.avcodec_find_decoder_by_name(decoder_name(codec));
  lk_vaapi_decoder* decoder = calloc(1, sizeof *decoder);
  if (!av_codec || !decoder)
    goto fail;

  decoder->context = lk_ff.avcodec_alloc_context3(av_codec);
  decoder->packet = lk_ff.av_packet_alloc();
  decoder->hw_frame = lk_ff.av_frame_alloc();
  if (!decoder->context || !decoder->packet || !decoder->hw_frame)
    goto fail;

  AVCodecContext* context = decoder->context;
  context->opaque = decoder;
  context->get_format = get_format;
  context->hw_device_ctx = lk_ff.av_buffer_ref(lk_ffmpeg_device());
  if (!context->hw_device_ctx)
    goto fail;
  /* Real-time video: output every frame as soon as it is decoded. */
  context->flags |= AV_CODEC_FLAG_LOW_DELAY;
  context->thread_count = 1;
  /* Decoded surfaces stay out of the pool while the renderer samples them:
   * one queued in WebRTC, one waiting to be shown, one on screen and one the
   * GPU may still be reading. */
  context->extra_hw_frames = 4;

  if (lk_ff.avcodec_open2(context, av_codec, NULL) < 0)
    goto fail;
  return decoder;

fail:
  lk_vaapi_decoder_destroy(decoder);
  return NULL;
}

void lk_vaapi_decoder_destroy(lk_vaapi_decoder* decoder) {
  if (!decoder)
    return;
  lk_ff.av_frame_free(&decoder->hw_frame);
  lk_ff.av_packet_free(&decoder->packet);
  lk_ff.avcodec_free_context(&decoder->context);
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
  int ret = lk_ff.avcodec_send_packet(decoder->context, packet);
  packet->data = NULL;
  packet->size = 0;

  if (decoder->hwaccel_failed)
    return LK_VAAPI_FATAL;
  return ret < 0 ? LK_VAAPI_ERROR : LK_VAAPI_OK;
}

lk_vaapi_status lk_vaapi_decoder_receive(lk_vaapi_decoder* decoder,
                                         lk_vaapi_surface** surface,
                                         int64_t* pts) {
  lk_ff.av_frame_unref(decoder->hw_frame);

  int ret = lk_ff.avcodec_receive_frame(decoder->context, decoder->hw_frame);
  if (decoder->hwaccel_failed)
    return LK_VAAPI_FATAL;
  if (ret == AVERROR(EAGAIN) || ret == AVERROR_EOF)
    return LK_VAAPI_AGAIN;
  if (ret < 0)
    return LK_VAAPI_ERROR;

  /* Anything but an 8-bit 4:2:0 VA surface means FFmpeg decoded in software
   * or the stream needs another layout, e.g. P010 for 10-bit. */
  if (decoder->hw_frame->format != AV_PIX_FMT_VAAPI ||
      !decoder->hw_frame->hw_frames_ctx ||
      ((AVHWFramesContext*)decoder->hw_frame->hw_frames_ctx->data)->sw_format !=
          AV_PIX_FMT_NV12)
    return LK_VAAPI_FATAL;

  *pts = decoder->hw_frame->pts;
  lk_vaapi_surface* out =
      lk_vaapi_surface_wrap(decoder->hw_frame, !lk_env_flag("LK_VAAPI_NO_DMABUF"));
  if (!out)
    return LK_VAAPI_ERROR;
  *surface = out;
  return LK_VAAPI_OK;
}
