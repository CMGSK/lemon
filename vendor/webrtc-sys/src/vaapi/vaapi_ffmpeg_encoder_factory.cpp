#include "vaapi_ffmpeg_encoder_factory.h"

#include "api/video_codecs/scalability_mode.h"
#include "api/video_codecs/video_encoder_factory_template.h"
#include "api/video_codecs/video_encoder_factory_template_libvpx_vp9_adapter.h"
#include "api/video_codecs/video_encoder_software_fallback_wrapper.h"
#include "ffmpeg_vaapi_encoder.h"
#include "rtc_base/logging.h"
#include "vaapi_ffmpeg_video_encoder.h"

#if defined(RTC_USE_LIBAOM_AV1_ENCODER)
#include "api/video_codecs/video_encoder_factory_template_libaom_av1_adapter.h"
#endif

namespace webrtc {

namespace {

using SoftwareFactory = VideoEncoderFactoryTemplate<
#if defined(RTC_USE_LIBAOM_AV1_ENCODER)
    LibaomAv1EncoderTemplateAdapter,
#endif
    LibvpxVp9EncoderTemplateAdapter>;

}  // namespace

VaapiFfmpegVideoEncoderFactory::VaapiFfmpegVideoEncoderFactory() {
  const unsigned codecs = lk_vaapi_encode_probe();
  if (codecs & (1u << LK_VAAPI_CODEC_AV1)) {
    formats_.push_back(SdpVideoFormat(SdpVideoFormat::AV1Profile0(),
                                      {ScalabilityMode::kL1T1}));
  }
  if (codecs & (1u << LK_VAAPI_CODEC_VP9))
    formats_.push_back(SdpVideoFormat::VP9Profile0());
  for (const SdpVideoFormat& format : formats_)
    RTC_LOG(LS_INFO) << "VA-API " << format.name << " encoder: "
                     << lk_vaapi_description();
}

bool VaapiFfmpegVideoEncoderFactory::IsSupported() {
  return lk_vaapi_encode_probe() != 0;
}

std::unique_ptr<VideoEncoder> VaapiFfmpegVideoEncoderFactory::Create(
    const Environment& env,
    const SdpVideoFormat& format) {
  lk_vaapi_codec codec;
  if (format.IsSameCodec(SdpVideoFormat::AV1Profile0()))
    codec = LK_VAAPI_CODEC_AV1;
  else if (format.IsSameCodec(SdpVideoFormat::VP9Profile0()))
    codec = LK_VAAPI_CODEC_VP9;
  else
    return nullptr;

  auto hardware = std::make_unique<VaapiFfmpegVideoEncoder>(env, codec);
  std::unique_ptr<VideoEncoder> software = SoftwareFactory().Create(env, format);
  if (!software)
    return hardware;
  return CreateVideoEncoderSoftwareFallbackWrapper(
      env, std::move(software), std::move(hardware),
      /*prefer_temporal_support=*/false);
}

std::vector<SdpVideoFormat> VaapiFfmpegVideoEncoderFactory::GetSupportedFormats()
    const {
  return formats_;
}

std::vector<SdpVideoFormat> VaapiFfmpegVideoEncoderFactory::GetImplementations()
    const {
  return formats_;
}

}  // namespace webrtc
