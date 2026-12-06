#include "vaapi_ffmpeg_video_encoder.h"

#include <algorithm>
#include <utility>

#include "../av1_bitstream.h"
#include "../single_layer_codec_info.h"
#include "api/video/encoded_image.h"
#include "api/video/video_codec_constants.h"
#include "api/video_codecs/scalability_mode.h"
#include "libyuv/convert_from.h"
#include "modules/video_coding/include/video_codec_interface.h"
#include "modules/video_coding/include/video_error_codes.h"
#include "rtc_base/logging.h"
#include "system_wrappers/include/clock.h"
#include "vaapi_surface_buffer.h"

namespace webrtc {

namespace {

VideoCodecType CodecType(lk_vaapi_codec codec) {
  return codec == LK_VAAPI_CODEC_AV1 ? kVideoCodecAV1 : kVideoCodecVP9;
}

const char* ImplementationName(lk_vaapi_codec codec) {
  return codec == LK_VAAPI_CODEC_AV1 ? "VAAPI AV1 (FFmpeg)"
                                     : "VAAPI VP9 (FFmpeg)";
}

}  // namespace

VaapiFfmpegVideoEncoder::VaapiFfmpegVideoEncoder(const Environment& env,
                                                 lk_vaapi_codec codec)
    : env_(env), codec_(codec), codec_type_(CodecType(codec)) {}

VaapiFfmpegVideoEncoder::~VaapiFfmpegVideoEncoder() {
  Release();
}

int32_t VaapiFfmpegVideoEncoder::InitEncode(const VideoCodec* settings,
                                            const Settings& /*settings*/) {
  if (!settings || settings->codecType != codec_type_ || settings->width < 1 ||
      settings->height < 1 || settings->maxFramerate == 0 ||
      settings->numberOfSimulcastStreams > 1) {
    return WEBRTC_VIDEO_CODEC_ERR_PARAMETER;
  }
  const auto scalability_mode = settings->GetScalabilityMode();
  if (scalability_mode && *scalability_mode != ScalabilityMode::kL1T1) {
    return WEBRTC_VIDEO_CODEC_ERR_PARAMETER;
  }

  Release();
  settings_ = *settings;
  sent_decodable_keyframe_ = false;
  keyframe_requested_ = true;
  sequence_header_.clear();
  svc_controller_ = ScalableVideoControllerNoLayering();

  int64_t start_bps = int64_t{settings_.startBitrate} * 1000;
  if (settings_.maxBitrate > 0)
    start_bps = std::min(start_bps, int64_t{settings_.maxBitrate} * 1000);
  target_bps_ = std::max<int64_t>(start_bps, 100'000);
  sending_ = true;
  return Open(target_bps_) ? WEBRTC_VIDEO_CODEC_OK : WEBRTC_VIDEO_CODEC_ERROR;
}

bool VaapiFfmpegVideoEncoder::Open(int64_t bps) {
  // Free the old encoder's surfaces before allocating the new one's.
  encoder_.reset();
  pending_.clear();
  const lk_vaapi_encoder_config config = {
      .width = settings_.width,
      .height = settings_.height,
      .framerate = static_cast<int>(settings_.maxFramerate),
      .bitrate = bps,
  };
  encoder_.reset(lk_vaapi_encoder_create(codec_, &config));
  if (!encoder_) {
    RTC_LOG(LS_ERROR) << ImplementationName(codec_) << ": cannot open a "
                      << settings_.width << "x" << settings_.height
                      << " encoder";
    return false;
  }
  rate_policy_.Configured(bps);
  RTC_LOG(LS_INFO) << ImplementationName(codec_) << ": " << settings_.width
                   << "x" << settings_.height << " @ "
                   << settings_.maxFramerate << " fps, " << bps / 1000
                   << " kbps";
  return true;
}

int32_t VaapiFfmpegVideoEncoder::RegisterEncodeCompleteCallback(
    EncodedImageCallback* callback) {
  callback_ = callback;
  return WEBRTC_VIDEO_CODEC_OK;
}

int32_t VaapiFfmpegVideoEncoder::Release() {
  encoder_.reset();
  pending_.clear();
  return WEBRTC_VIDEO_CODEC_OK;
}

int32_t VaapiFfmpegVideoEncoder::Encode(
    const VideoFrame& frame,
    const std::vector<VideoFrameType>* frame_types) {
  if (!encoder_ || !callback_)
    return WEBRTC_VIDEO_CODEC_UNINITIALIZED;
  if (frame_types && !frame_types->empty() &&
      (*frame_types)[0] == VideoFrameType::kEmptyFrame) {
    return WEBRTC_VIDEO_CODEC_NO_OUTPUT;
  }
  if (!sending_)
    return WEBRTC_VIDEO_CODEC_NO_OUTPUT;
  if (frame.width() != settings_.width || frame.height() != settings_.height) {
    RTC_LOG(LS_WARNING) << ImplementationName(codec_) << ": got a "
                        << frame.width() << "x" << frame.height()
                        << " frame for a " << settings_.width << "x"
                        << settings_.height << " encoder";
    return WEBRTC_VIDEO_CODEC_ERR_PARAMETER;
  }

  bool keyframe = keyframe_requested_ || !sent_decodable_keyframe_ ||
                  (frame_types && !frame_types->empty() &&
                   (*frame_types)[0] == VideoFrameType::kVideoFrameKey);
  if (rate_policy_.ShouldReconfigure(
          target_bps_, env_.clock().TimeInMilliseconds(), keyframe)) {
    if (!Open(target_bps_))
      return WEBRTC_VIDEO_CODEC_FALLBACK_SOFTWARE;
    keyframe = true;
  }

  const int64_t pts = next_pts_++;
  if (!Upload(frame, pts, keyframe))
    return WEBRTC_VIDEO_CODEC_FALLBACK_SOFTWARE;
  pending_.push_back({pts, frame});

  lk_vaapi_packet packet;
  for (;;) {
    const lk_vaapi_status status =
        lk_vaapi_encoder_receive(encoder_.get(), &packet);
    if (status == LK_VAAPI_AGAIN)
      return WEBRTC_VIDEO_CODEC_OK;
    if (status != LK_VAAPI_OK)
      return WEBRTC_VIDEO_CODEC_FALLBACK_SOFTWARE;
    Deliver(packet);
  }
}

bool VaapiFfmpegVideoEncoder::Upload(const VideoFrame& frame,
                                     int64_t pts,
                                     bool keyframe) {
  const scoped_refptr<VideoFrameBuffer> buffer = frame.video_frame_buffer();
  if (const VaapiSurfaceBuffer* surface =
          VaapiSurfaceBuffer::FromNative(buffer.get())) {
    if (lk_vaapi_encoder_send_surface(encoder_.get(), surface->surface(), pts,
                                      keyframe) == LK_VAAPI_OK)
      return true;
    RTC_LOG(LS_ERROR) << ImplementationName(codec_) << ": encode failed";
    return false;
  }

  lk_vaapi_frame nv12 = {.width = buffer->width(), .height = buffer->height()};

  if (buffer->type() == VideoFrameBuffer::Type::kNV12) {
    const NV12BufferInterface* source = buffer->GetNV12();
    nv12.y = source->DataY();
    nv12.stride_y = source->StrideY();
    nv12.uv = source->DataUV();
    nv12.stride_uv = source->StrideUV();
  } else {
    const scoped_refptr<I420BufferInterface> i420 = buffer->ToI420();
    if (!i420)
      return false;
    const int chroma_width = (nv12.width + 1) / 2;
    const int chroma_height = (nv12.height + 1) / 2;
    nv12.stride_y = nv12.width;
    nv12.stride_uv = chroma_width * 2;
    nv12_.resize(size_t(nv12.stride_y) * nv12.height +
                 size_t(nv12.stride_uv) * chroma_height);
    uint8_t* y = nv12_.data();
    uint8_t* uv = y + size_t(nv12.stride_y) * nv12.height;
    libyuv::I420ToNV12(i420->DataY(), i420->StrideY(), i420->DataU(),
                       i420->StrideU(), i420->DataV(), i420->StrideV(), y,
                       nv12.stride_y, uv, nv12.stride_uv, nv12.width,
                       nv12.height);
    nv12.y = y;
    nv12.uv = uv;
  }

  if (lk_vaapi_encoder_send(encoder_.get(), &nv12, pts, keyframe) !=
      LK_VAAPI_OK) {
    RTC_LOG(LS_ERROR) << ImplementationName(codec_) << ": encode failed";
    return false;
  }
  return true;
}

void VaapiFfmpegVideoEncoder::Deliver(const lk_vaapi_packet& packet) {
  while (!pending_.empty() && pending_.front().pts < packet.pts)
    pending_.pop_front();
  if (pending_.empty() || pending_.front().pts != packet.pts) {
    RTC_LOG(LS_WARNING) << ImplementationName(codec_)
                        << ": packet for an unknown frame";
    return;
  }
  const VideoFrame frame = std::move(pending_.front().frame);
  pending_.pop_front();

  const bool keyframe = packet.keyframe != 0;
  std::vector<uint8_t> data(packet.data, packet.data + packet.size);
  if (codec_ == LK_VAAPI_CODEC_AV1 && !PrepareAv1(data, keyframe)) {
    // A dropped frame breaks the reference chain: start a new one.
    keyframe_requested_ = true;
    return;
  }
  if (keyframe) {
    sent_decodable_keyframe_ = true;
    keyframe_requested_ = false;
  }

  EncodedImage image;
  image.SetEncodedData(EncodedImageBuffer::Create(data.data(), data.size()));
  image._encodedWidth = settings_.width;
  image._encodedHeight = settings_.height;
  image.SetRtpTimestamp(frame.rtp_timestamp());
  image.SetSimulcastIndex(0);
  image.ntp_time_ms_ = frame.ntp_time_ms();
  image.capture_time_ms_ = frame.render_time_ms();
  image.rotation_ = frame.rotation();
  image.SetColorSpace(frame.color_space());
  image.content_type_ = VideoContentType::UNSPECIFIED;
  image.timing_.flags = VideoSendTiming::kInvalid;
  image._frameType =
      keyframe ? VideoFrameType::kVideoFrameKey : VideoFrameType::kVideoFrameDelta;
  image.qp_ = -1;

  CodecSpecificInfo info;
  livekit::FillSingleLayerCodecSpecific(&info, codec_type_, settings_.width,
                                        settings_.height, keyframe,
                                        &svc_controller_);
  const auto result = callback_->OnEncodedImage(image, &info);
  if (result.error != EncodedImageCallback::Result::OK) {
    RTC_LOG(LS_WARNING) << ImplementationName(codec_)
                        << ": OnEncodedImage failed " << result.error;
  }
}

bool VaapiFfmpegVideoEncoder::PrepareAv1(std::vector<uint8_t>& data,
                                         bool keyframe) {
  livekit::av1::NormalizeForRtp(&data);
  if (data.empty())
    return false;
  std::vector<uint8_t> sequence_header;
  if (livekit::av1::ExtractSequenceHeaderObu(data.data(), data.size(),
                                             &sequence_header)) {
    sequence_header_ = std::move(sequence_header);
  }
  if (keyframe) {
    livekit::av1::EnsureSequenceHeaderOnKeyframe(&data, sequence_header_);
    if (!livekit::av1::HasSequenceHeaderObu(data.data(), data.size())) {
      RTC_LOG(LS_WARNING) << "VAAPI AV1: keyframe without a sequence header";
      return false;
    }
  }
  if (!livekit::av1::IsWebRtcParseable(data.data(), data.size())) {
    RTC_LOG(LS_ERROR) << "VAAPI AV1: bitstream not parseable by WebRTC ("
                      << data.size() << " bytes)";
    return false;
  }
  return true;
}

void VaapiFfmpegVideoEncoder::SetRates(const RateControlParameters& parameters) {
  const int64_t bps = parameters.bitrate.get_sum_bps();
  if (bps == 0) {
    sending_ = false;
    return;
  }
  if (!sending_)
    keyframe_requested_ = true;
  sending_ = true;
  target_bps_ = settings_.maxBitrate > 0
                    ? std::min(bps, int64_t{settings_.maxBitrate} * 1000)
                    : bps;
}

VideoEncoder::EncoderInfo VaapiFfmpegVideoEncoder::GetEncoderInfo() const {
  EncoderInfo info;
  info.implementation_name = ImplementationName(codec_);
  info.is_hardware_accelerated = true;
  // The bitrate only changes when the encoder reopens, so let WebRTC's frame
  // dropper hold it to the target in between.
  info.has_trusted_rate_controller = false;
  // Takes captured VA surfaces as they are; other native buffers it copies.
  info.supports_native_handle = true;
  info.supports_simulcast = false;
  info.scaling_settings = VideoEncoder::ScalingSettings::kOff;
  // NV12 surfaces have whole chroma samples.
  info.requested_resolution_alignment = 2;
  info.apply_alignment_to_all_simulcast_layers = true;
  info.preferred_pixel_formats = {VideoFrameBuffer::Type::kNV12,
                                  VideoFrameBuffer::Type::kI420};
  return info;
}

}  // namespace webrtc
