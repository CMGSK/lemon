#include "vaapi_decoder_factory.h"

#include "absl/strings/match.h"
#include "api/video_codecs/video_decoder_software_fallback_wrapper.h"
#include "media/base/media_constants.h"
#include "modules/video_coding/codecs/av1/dav1d_decoder.h"  // nogncheck
#include "modules/video_coding/codecs/h264/include/h264.h"
#include "modules/video_coding/codecs/vp9/include/vp9.h"
#include "rtc_base/logging.h"
#include "vaapi_video_decoder.h"

namespace webrtc {

namespace {

std::vector<SdpVideoFormat> FormatsFor(unsigned profiles) {
  std::vector<SdpVideoFormat> formats;

  std::vector<H264Profile> h264_profiles;
  if (profiles & LK_VAAPI_H264_CONSTRAINED_BASELINE) {
    // libwebrtc's own encoders signal plain Baseline. Its FMO/ASO tools are
    // unused in practice, and the software decoder (FFmpeg) lacks them too.
    h264_profiles.push_back(H264Profile::kProfileConstrainedBaseline);
    h264_profiles.push_back(H264Profile::kProfileBaseline);
  }
  if (profiles & LK_VAAPI_H264_MAIN)
    h264_profiles.push_back(H264Profile::kProfileMain);
  if (profiles & LK_VAAPI_H264_HIGH) {
    // FFmpeg decodes Constrained High as High.
    h264_profiles.push_back(H264Profile::kProfileHigh);
    h264_profiles.push_back(H264Profile::kProfileConstrainedHigh);
  }
  for (H264Profile profile : h264_profiles) {
    for (const char* packetization_mode : {"1", "0"}) {
      formats.push_back(
          CreateH264Format(profile, H264Level::kLevel5_1, packetization_mode));
    }
  }

  if (profiles & LK_VAAPI_H265_MAIN)
    formats.push_back(SdpVideoFormat::H265());
  if (profiles & LK_VAAPI_VP9_PROFILE0)
    formats.push_back(SdpVideoFormat::VP9Profile0());
  if (profiles & LK_VAAPI_AV1_PROFILE0)
    formats.push_back(SdpVideoFormat::AV1Profile0());
  return formats;
}

}  // namespace

VaapiVideoDecoderFactory::VaapiVideoDecoderFactory()
    : supported_formats_(FormatsFor(lk_vaapi_probe())) {
  RTC_LOG(LS_INFO) << "VA-API decoder factory: " << supported_formats_.size()
                   << " formats (" << lk_vaapi_description() << ")";
}

bool VaapiVideoDecoderFactory::IsSupported() {
  return lk_vaapi_probe() != 0;
}

std::vector<SdpVideoFormat> VaapiVideoDecoderFactory::GetSupportedFormats()
    const {
  return supported_formats_;
}

std::unique_ptr<VideoDecoder> VaapiVideoDecoderFactory::Create(
    const Environment& env,
    const SdpVideoFormat& format) {
  if (!format.IsCodecInList(supported_formats_))
    return nullptr;

  // The software decoders livekit_ffi::VideoDecoderFactory would otherwise
  // create, used when the GPU cannot decode a stream.
  if (absl::EqualsIgnoreCase(format.name, kH264CodecName)) {
    return CreateVideoDecoderSoftwareFallbackWrapper(
        env, H264Decoder::Create(),
        std::make_unique<VaapiVideoDecoder>(LK_VAAPI_CODEC_H264));
  }
  if (absl::EqualsIgnoreCase(format.name, kVp9CodecName)) {
    return CreateVideoDecoderSoftwareFallbackWrapper(
        env, VP9Decoder::Create(),
        std::make_unique<VaapiVideoDecoder>(LK_VAAPI_CODEC_VP9));
  }
  if (absl::EqualsIgnoreCase(format.name, kAv1CodecName)) {
#if defined(RTC_DAV1D_IN_INTERNAL_DECODER_FACTORY)
    return CreateVideoDecoderSoftwareFallbackWrapper(
        env, CreateDav1dDecoder(env),
        std::make_unique<VaapiVideoDecoder>(LK_VAAPI_CODEC_AV1));
#else
    return std::make_unique<VaapiVideoDecoder>(LK_VAAPI_CODEC_AV1);
#endif
  }
  if (absl::EqualsIgnoreCase(format.name, kH265CodecName)) {
    // libwebrtc has no software H265 decoder to fall back to.
    return std::make_unique<VaapiVideoDecoder>(LK_VAAPI_CODEC_H265);
  }
  return nullptr;
}

}  // namespace webrtc
