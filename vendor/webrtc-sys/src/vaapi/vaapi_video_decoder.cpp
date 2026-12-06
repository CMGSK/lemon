#include "vaapi_video_decoder.h"

#include <cstdio>
#include <optional>

#include "api/make_ref_counted.h"
#include "api/video/nv12_buffer.h"
#include "api/video/video_frame.h"
#include "libyuv/planar_functions.h"
#include "modules/video_coding/include/video_error_codes.h"
#include "rtc_base/logging.h"
#include "vaapi_surface_buffer.h"

namespace webrtc {

namespace {

// Bitstream errors in a row before giving up on the GPU. Each error makes the
// receiver request a keyframe, so this many means keyframes do not help.
constexpr int kMaxConsecutiveErrors = 10;

const char* CodecName(lk_vaapi_codec codec) {
  switch (codec) {
    case LK_VAAPI_CODEC_H264:
      return "H264";
    case LK_VAAPI_CODEC_H265:
      return "H265";
    case LK_VAAPI_CODEC_VP9:
      return "VP9";
    case LK_VAAPI_CODEC_AV1:
      return "AV1";
  }
  return "?";
}

VideoCodecType CodecType(lk_vaapi_codec codec) {
  switch (codec) {
    case LK_VAAPI_CODEC_H264:
      return kVideoCodecH264;
    case LK_VAAPI_CODEC_H265:
      return kVideoCodecH265;
    case LK_VAAPI_CODEC_VP9:
      return kVideoCodecVP9;
    case LK_VAAPI_CODEC_AV1:
      return kVideoCodecAV1;
  }
  return kVideoCodecGeneric;
}

}  // namespace

VaapiVideoDecoder::VaapiVideoDecoder(lk_vaapi_codec codec)
    : codec_(codec), buffer_pool_(/*zero_initialize=*/false) {}

VaapiVideoDecoder::~VaapiVideoDecoder() {
  Release();
}

bool VaapiVideoDecoder::Configure(const Settings& settings) {
  if (settings.codec_type() != CodecType(codec_)) {
    RTC_LOG(LS_ERROR) << "VA-API decoder for " << CodecName(codec_)
                      << " configured with another codec";
    return false;
  }
  Release();

  if (settings.buffer_pool_size() &&
      !buffer_pool_.Resize(*settings.buffer_pool_size())) {
    return false;
  }

  decoder_ = lk_vaapi_decoder_create(codec_);
  if (!decoder_) {
    RTC_LOG(LS_WARNING) << "Could not open the VA-API " << CodecName(codec_)
                        << " decoder; decoding in software";
    std::fprintf(stderr,
                 "[vaapi] Could not open the VA-API %s decoder; decoding in "
                 "software\n",
                 CodecName(codec_));
    return false;
  }

  RTC_LOG(LS_INFO) << "Decoding " << CodecName(codec_)
                   << " on the GPU with VA-API (" << lk_vaapi_description()
                   << ")";
  std::fprintf(stderr, "[vaapi] Decoding %s on the GPU with VA-API (%s)\n",
               CodecName(codec_), lk_vaapi_description());
  return true;
}

int32_t VaapiVideoDecoder::Decode(const EncodedImage& input_image,
                                  int64_t /*render_time_ms*/) {
  if (!decoder_ || !callback_)
    return WEBRTC_VIDEO_CODEC_UNINITIALIZED;
  if (!input_image.data() || !input_image.size())
    return WEBRTC_VIDEO_CODEC_ERR_PARAMETER;

  lk_vaapi_status status = lk_vaapi_decoder_send(
      decoder_, input_image.data(), input_image.size(),
      input_image.RtpTimestamp());

  // A spatially scalable (SVC) VP9/AV1 frame can decode to one picture per
  // layer; like libvpx and dav1d, deliver only the last, highest layer.
  scoped_refptr<VideoFrameBuffer> buffer;
  int64_t pts = 0;
  while (status == LK_VAAPI_OK) {
    lk_vaapi_surface* surface = nullptr;
    status = lk_vaapi_decoder_receive(decoder_, &surface, &pts);
    if (status != LK_VAAPI_OK)
      break;
    buffer = Wrap(surface);
    if (!buffer)
      return WEBRTC_VIDEO_CODEC_MEMORY;
  }

  if (status == LK_VAAPI_FATAL) {
    RTC_LOG(LS_WARNING) << "VA-API cannot decode this " << CodecName(codec_)
                        << " stream; falling back to software";
    std::fprintf(stderr,
                 "[vaapi] VA-API cannot decode this %s stream; falling back "
                 "to software\n",
                 CodecName(codec_));
    return WEBRTC_VIDEO_CODEC_FALLBACK_SOFTWARE;
  }
  if (status == LK_VAAPI_ERROR) {
    if (++consecutive_errors_ >= kMaxConsecutiveErrors) {
      RTC_LOG(LS_WARNING) << "VA-API " << CodecName(codec_) << " decoder failed "
                          << consecutive_errors_
                          << " times in a row; falling back to software";
      return WEBRTC_VIDEO_CODEC_FALLBACK_SOFTWARE;
    }
    // Makes the receiver request a keyframe.
    return WEBRTC_VIDEO_CODEC_ERROR;
  }

  if (!buffer)
    return WEBRTC_VIDEO_CODEC_OK;
  consecutive_errors_ = 0;

  VideoFrame decoded = VideoFrame::Builder()
                           .set_video_frame_buffer(buffer)
                           .set_rtp_timestamp(static_cast<uint32_t>(pts))
                           .set_rotation(input_image.rotation_)
                           .set_color_space(input_image.ColorSpace())
                           .build();
  callback_->Decoded(decoded, std::nullopt, std::nullopt);
  return WEBRTC_VIDEO_CODEC_OK;
}

scoped_refptr<VideoFrameBuffer> VaapiVideoDecoder::Wrap(
    lk_vaapi_surface* surface) {
  if (lk_vaapi_surface_dmabuf(surface))
    return make_ref_counted<VaapiSurfaceBuffer>(surface);

  int width = 0;
  int height = 0;
  lk_vaapi_surface_size(surface, &width, &height);
  scoped_refptr<NV12Buffer> buffer =
      buffer_pool_.CreateNV12Buffer(width, height);
  bool read = buffer && lk_vaapi_surface_read(
                            surface,
                            [](void* context, const lk_vaapi_frame* frame) {
                              auto* nv12 = static_cast<NV12Buffer*>(context);
                              libyuv::NV12Copy(
                                  frame->y, frame->stride_y, frame->uv,
                                  frame->stride_uv, nv12->MutableDataY(),
                                  nv12->StrideY(), nv12->MutableDataUV(),
                                  nv12->StrideUV(), frame->width,
                                  frame->height);
                            },
                            buffer.get());
  lk_vaapi_surface_release(surface);
  return read ? buffer : nullptr;
}

int32_t VaapiVideoDecoder::RegisterDecodeCompleteCallback(
    DecodedImageCallback* callback) {
  callback_ = callback;
  return WEBRTC_VIDEO_CODEC_OK;
}

int32_t VaapiVideoDecoder::Release() {
  lk_vaapi_decoder_destroy(decoder_);
  decoder_ = nullptr;
  consecutive_errors_ = 0;
  buffer_pool_.Release();
  return WEBRTC_VIDEO_CODEC_OK;
}

VideoDecoder::DecoderInfo VaapiVideoDecoder::GetDecoderInfo() const {
  DecoderInfo info;
  info.implementation_name = "VA-API (FFmpeg)";
  info.is_hardware_accelerated = true;
  return info;
}

}  // namespace webrtc
