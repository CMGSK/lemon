#ifndef WEBRTC_VAAPI_FFMPEG_VIDEO_ENCODER_H_
#define WEBRTC_VAAPI_FFMPEG_VIDEO_ENCODER_H_

#include <cstdint>
#include <deque>
#include <memory>
#include <vector>

#include "api/environment/environment.h"
#include "api/video/video_frame.h"
#include "api/video_codecs/video_encoder.h"
#include "ffmpeg_vaapi_encoder.h"
#include "modules/video_coding/svc/scalable_video_controller_no_layering.h"
#include "vaapi_rate_policy.h"

namespace webrtc {

// Encodes VP9 or AV1 on the GPU with VA-API through the system FFmpeg (see
// ffmpeg_vaapi_encoder.h). Single layer, no B-frames, keyframes on request.
// Returns WEBRTC_VIDEO_CODEC_FALLBACK_SOFTWARE when the GPU fails, so wrap it
// in a software fallback.
class VaapiFfmpegVideoEncoder : public VideoEncoder {
 public:
  VaapiFfmpegVideoEncoder(const Environment& env, lk_vaapi_codec codec);
  ~VaapiFfmpegVideoEncoder() override;
  VaapiFfmpegVideoEncoder(const VaapiFfmpegVideoEncoder&) = delete;
  VaapiFfmpegVideoEncoder& operator=(const VaapiFfmpegVideoEncoder&) = delete;

  int32_t InitEncode(const VideoCodec* codec_settings,
                     const Settings& settings) override;
  int32_t RegisterEncodeCompleteCallback(
      EncodedImageCallback* callback) override;
  int32_t Release() override;
  int32_t Encode(const VideoFrame& frame,
                 const std::vector<VideoFrameType>* frame_types) override;
  void SetRates(const RateControlParameters& parameters) override;
  EncoderInfo GetEncoderInfo() const override;

 private:
  struct EncoderDeleter {
    void operator()(lk_vaapi_encoder* encoder) const {
      lk_vaapi_encoder_destroy(encoder);
    }
  };
  using EncoderPtr = std::unique_ptr<lk_vaapi_encoder, EncoderDeleter>;

  // What an output packet needs from the frame it came from.
  struct PendingFrame {
    int64_t pts;
    VideoFrame frame;
  };

  bool Open(int64_t bps);
  bool Upload(const VideoFrame& frame, int64_t pts, bool keyframe);
  void Deliver(const lk_vaapi_packet& packet);
  bool PrepareAv1(std::vector<uint8_t>& data, bool keyframe);

  const Environment& env_;
  const lk_vaapi_codec codec_;
  const VideoCodecType codec_type_;

  EncoderPtr encoder_;
  EncodedImageCallback* callback_ = nullptr;
  VideoCodec settings_{};
  int64_t next_pts_ = 0;
  std::deque<PendingFrame> pending_;
  std::vector<uint8_t> nv12_;

  // Rate state: the target WebRTC last asked for, and when to reopen for it.
  int64_t target_bps_ = 0;
  bool sending_ = false;
  bool keyframe_requested_ = false;
  VaapiRatePolicy rate_policy_;

  // AV1: the RTP packetizer needs the sequence header on every keyframe.
  bool sent_decodable_keyframe_ = false;
  std::vector<uint8_t> sequence_header_;
  ScalableVideoControllerNoLayering svc_controller_;
};

}  // namespace webrtc

#endif  // WEBRTC_VAAPI_FFMPEG_VIDEO_ENCODER_H_
