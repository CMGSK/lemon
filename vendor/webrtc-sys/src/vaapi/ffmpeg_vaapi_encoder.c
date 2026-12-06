/*
 * VA-API encoding through the system FFmpeg, which ffmpeg_vaapi_runtime.c
 * loads. Nothing here may reference an av* symbol by name.
 */

#define _GNU_SOURCE
#include "ffmpeg_vaapi_encoder.h"

#include <limits.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>

#include "ffmpeg_vaapi_runtime.h"

static pthread_once_t probe_once = PTHREAD_ONCE_INIT;
static unsigned probed_codecs;

static size_t open_encoders;

static const char* encoder_name(lk_vaapi_codec codec) {
  switch (codec) {
    case LK_VAAPI_CODEC_VP9:
      return "vp9_vaapi";
    case LK_VAAPI_CODEC_AV1:
      return "av1_vaapi";
    case LK_VAAPI_CODEC_H264:
    case LK_VAAPI_CODEC_H265:
      break;
  }
  return NULL;
}

static VAProfile va_profile(lk_vaapi_codec codec) {
  return codec == LK_VAAPI_CODEC_VP9 ? VAProfileVP9Profile0
                                     : VAProfileAV1Profile0;
}

static void probe(void) {
  if (lk_env_flag("LK_DISABLE_VAAPI_ENCODER")) {
    fprintf(stderr, "[vaapi] VA-API encoding disabled by LK_DISABLE_VAAPI_ENCODER\n");
    return;
  }
  if (!lk_ffmpeg_device())
    return;

  static const VAEntrypoint encode[] = {VAEntrypointEncSlice,
                                        VAEntrypointEncSliceLP};
  static const lk_vaapi_codec codecs[] = {LK_VAAPI_CODEC_VP9,
                                          LK_VAAPI_CODEC_AV1};
  for (size_t i = 0; i < sizeof codecs / sizeof codecs[0]; i++) {
    lk_vaapi_codec codec = codecs[i];
    if (lk_ff.avcodec_find_encoder_by_name(encoder_name(codec)) &&
        lk_va_has_entrypoint(va_profile(codec), encode, 2))
      probed_codecs |= 1u << codec;
  }
}

unsigned lk_vaapi_encode_probe(void) {
  pthread_once(&probe_once, probe);
  return probed_codecs;
}

struct lk_vaapi_encoder {
  AVCodecContext* context;
  /* Upload targets; the context holds its own reference. */
  AVBufferRef* frames;
  AVFrame* upload;
  AVPacket* packet;
};

static AVBufferRef* create_frames(int width, int height) {
  AVBufferRef* frames_ref = lk_ff.av_hwframe_ctx_alloc(lk_ffmpeg_device());
  if (!frames_ref)
    return NULL;
  AVHWFramesContext* frames = (AVHWFramesContext*)frames_ref->data;
  frames->format = AV_PIX_FMT_VAAPI;
  frames->sw_format = AV_PIX_FMT_NV12;
  frames->width = width;
  frames->height = height;
  /* A dynamic pool: a surface is in flight only between send and receive. */
  frames->initial_pool_size = 0;
  if (lk_ff.av_hwframe_ctx_init(frames_ref) < 0)
    lk_ff.av_buffer_unref(&frames_ref);
  return frames_ref;
}

static int set_option(AVCodecContext* context, const char* name,
                      const char* value) {
  if (lk_ff.av_opt_set(context->priv_data, name, value, 0) >= 0)
    return 1;
  fprintf(stderr, "[vaapi] encoder rejected %s=%s\n", name, value);
  return 0;
}

lk_vaapi_encoder* lk_vaapi_encoder_create(lk_vaapi_codec codec,
                                          const lk_vaapi_encoder_config* config) {
  if (!(lk_vaapi_encode_probe() & (1u << codec)) || config->width < 1 ||
      config->height < 1 || config->framerate < 1 || config->bitrate < 1)
    return NULL;

  const AVCodec* av_codec = lk_ff.avcodec_find_encoder_by_name(encoder_name(codec));
  lk_vaapi_encoder* encoder = calloc(1, sizeof *encoder);
  if (!av_codec || !encoder)
    goto fail;

  encoder->frames = create_frames(config->width, config->height);
  encoder->context = lk_ff.avcodec_alloc_context3(av_codec);
  encoder->upload = lk_ff.av_frame_alloc();
  encoder->packet = lk_ff.av_packet_alloc();
  if (!encoder->frames || !encoder->context || !encoder->upload ||
      !encoder->packet)
    goto fail;

  AVCodecContext* context = encoder->context;
  context->width = config->width;
  context->height = config->height;
  context->pix_fmt = AV_PIX_FMT_VAAPI;
  context->sw_pix_fmt = AV_PIX_FMT_NV12;
  context->hw_frames_ctx = lk_ff.av_buffer_ref(encoder->frames);
  if (!context->hw_frames_ctx)
    goto fail;
  context->framerate = (AVRational){config->framerate, 1};
  context->time_base = (AVRational){1, config->framerate};
  /* AV1 runs CBR: in VBR, AMD's encoder ignores the buffer size for
   * keyframes and sends 500-800 KB at 1440p whatever the bitrate, which
   * stalls the pacer for seconds. CBR keeps them to about 0.2 s of bitrate.
   * Its filler goes in padding OBUs, which the RTP packetizer drops, so a
   * static screen still sends almost nothing. VP9 has no padding OBUs and
   * stays VBR. */
  const char* rc_mode = codec == LK_VAAPI_CODEC_AV1 ? "CBR" : "VBR";
  context->bit_rate = config->bitrate;
  context->rc_max_rate = config->bitrate;
  /* A quarter second of video bounds how far one frame (a keyframe, a
   * scroll) can burst over the average before the pacer has to queue it. */
  context->rc_buffer_size = (int)(config->bitrate / 4 > INT_MAX
                                      ? INT_MAX
                                      : config->bitrate / 4);
  /* Real-time: every frame references only earlier ones, and keyframes come
   * only when lk_vaapi_encoder_send asks for one. */
  context->max_b_frames = 0;
  context->gop_size = INT_MAX;
  if (!set_option(context, "rc_mode", rc_mode) ||
      !set_option(context, "async_depth", "1"))
    goto fail;

  if (lk_ff.avcodec_open2(context, av_codec, NULL) < 0)
    goto fail;
  __atomic_add_fetch(&open_encoders, 1, __ATOMIC_RELAXED);
  return encoder;

fail:
  if (encoder) {
    lk_ff.av_packet_free(&encoder->packet);
    lk_ff.av_frame_free(&encoder->upload);
    lk_ff.avcodec_free_context(&encoder->context);
    lk_ff.av_buffer_unref(&encoder->frames);
    free(encoder);
  }
  return NULL;
}

void lk_vaapi_encoder_destroy(lk_vaapi_encoder* encoder) {
  if (!encoder)
    return;
  lk_ff.av_packet_free(&encoder->packet);
  lk_ff.av_frame_free(&encoder->upload);
  lk_ff.avcodec_free_context(&encoder->context);
  lk_ff.av_buffer_unref(&encoder->frames);
  free(encoder);
  __atomic_sub_fetch(&open_encoders, 1, __ATOMIC_RELAXED);
}

lk_vaapi_status lk_vaapi_encoder_send(lk_vaapi_encoder* encoder,
                                      const lk_vaapi_frame* frame,
                                      int64_t pts,
                                      int keyframe) {
  AVCodecContext* context = encoder->context;
  if (frame->width != context->width || frame->height != context->height)
    return LK_VAAPI_ERROR;

  AVFrame* upload = encoder->upload;
  if (lk_ff.av_hwframe_get_buffer(encoder->frames, upload, 0) < 0)
    return LK_VAAPI_ERROR;

  /* Borrows the caller's planes for the duration of the upload. */
  AVFrame source = {0};
  source.format = AV_PIX_FMT_NV12;
  source.width = frame->width;
  source.height = frame->height;
  source.data[0] = (uint8_t*)frame->y;
  source.linesize[0] = frame->stride_y;
  source.data[1] = (uint8_t*)frame->uv;
  source.linesize[1] = frame->stride_uv;

  lk_vaapi_status status = LK_VAAPI_ERROR;
  if (lk_ff.av_hwframe_transfer_data(upload, &source, 0) >= 0) {
    upload->pts = pts;
    upload->pict_type = keyframe ? AV_PICTURE_TYPE_I : AV_PICTURE_TYPE_NONE;
    if (lk_ff.avcodec_send_frame(context, upload) >= 0)
      status = LK_VAAPI_OK;
  }
  lk_ff.av_frame_unref(upload);
  return status;
}

lk_vaapi_status lk_vaapi_encoder_send_surface(lk_vaapi_encoder* encoder,
                                              const lk_vaapi_surface* surface,
                                              int64_t pts,
                                              int keyframe) {
  AVCodecContext* context = encoder->context;
  const AVFrame* frame = lk_vaapi_surface_frame(surface);
  if (frame->width != context->width || frame->height != context->height)
    return LK_VAAPI_ERROR;

  AVFrame* input = encoder->upload;
  if (lk_ff.av_frame_ref(input, frame) < 0)
    return LK_VAAPI_ERROR;
  input->pts = pts;
  input->pict_type = keyframe ? AV_PICTURE_TYPE_I : AV_PICTURE_TYPE_NONE;
  lk_vaapi_status status =
      lk_ff.avcodec_send_frame(context, input) >= 0 ? LK_VAAPI_OK : LK_VAAPI_ERROR;
  lk_ff.av_frame_unref(input);
  return status;
}

lk_vaapi_status lk_vaapi_encoder_receive(lk_vaapi_encoder* encoder,
                                         lk_vaapi_packet* packet) {
  AVPacket* out = encoder->packet;
  lk_ff.av_packet_unref(out);
  int ret = lk_ff.avcodec_receive_packet(encoder->context, out);
  if (ret == AVERROR(EAGAIN) || ret == AVERROR_EOF)
    return LK_VAAPI_AGAIN;
  if (ret < 0)
    return LK_VAAPI_ERROR;
  packet->data = out->data;
  packet->size = (size_t)out->size;
  packet->pts = out->pts;
  packet->keyframe = (out->flags & AV_PKT_FLAG_KEY) != 0;
  return LK_VAAPI_OK;
}

size_t lk_vaapi_encoder_count(void) {
  return __atomic_load_n(&open_encoders, __ATOMIC_RELAXED);
}
