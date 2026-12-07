#ifndef WEBRTC_VAAPI_FFMPEG_ENCODER_FACTORY_H_
#define WEBRTC_VAAPI_FFMPEG_ENCODER_FACTORY_H_

#include <memory>
#include <vector>

#include "api/environment/environment.h"
#include "api/video_codecs/sdp_video_format.h"
#include "api/video_codecs/video_encoder_factory.h"

namespace webrtc {

// VP9 and AV1 encoders on the GPU (VaapiFfmpegVideoEncoder), for the codecs
// lk_vaapi_encode_probe() found. Each encoder falls back to libvpx or libaom
// when the GPU cannot open or keep encoding the stream.
class VaapiFfmpegVideoEncoderFactory : public VideoEncoderFactory {
 public:
  VaapiFfmpegVideoEncoderFactory();

  static bool IsSupported();

  std::unique_ptr<VideoEncoder> Create(const Environment& env,
                                       const SdpVideoFormat& format) override;
  std::vector<SdpVideoFormat> GetSupportedFormats() const override;
  std::vector<SdpVideoFormat> GetImplementations() const override;

 private:
  std::vector<SdpVideoFormat> formats_;
};

}  // namespace webrtc

#endif  // WEBRTC_VAAPI_FFMPEG_ENCODER_FACTORY_H_
