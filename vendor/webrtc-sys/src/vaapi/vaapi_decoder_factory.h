#ifndef WEBRTC_VAAPI_DECODER_FACTORY_H_
#define WEBRTC_VAAPI_DECODER_FACTORY_H_

#include <memory>
#include <vector>

#include "api/environment/environment.h"
#include "api/video_codecs/sdp_video_format.h"
#include "api/video_codecs/video_decoder_factory.h"

namespace webrtc {

// Advertises the codecs the VA-API device decodes (probed once, see
// lk_vaapi_probe) and creates VaapiVideoDecoders for them, each wrapped so
// that libwebrtc falls back to its software decoder if the GPU fails.
class VaapiVideoDecoderFactory : public VideoDecoderFactory {
 public:
  VaapiVideoDecoderFactory();

  // Whether VA-API decodes any of H264, H265, VP9 or AV1 on this machine.
  static bool IsSupported();

  std::vector<SdpVideoFormat> GetSupportedFormats() const override;
  std::unique_ptr<VideoDecoder> Create(const Environment& env,
                                       const SdpVideoFormat& format) override;

 private:
  std::vector<SdpVideoFormat> supported_formats_;
};

}  // namespace webrtc

#endif  // WEBRTC_VAAPI_DECODER_FACTORY_H_
