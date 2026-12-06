#ifndef WEBRTC_VAAPI_VIDEO_DECODER_H_
#define WEBRTC_VAAPI_VIDEO_DECODER_H_

#include "api/video/video_codec_type.h"
#include "api/video_codecs/video_decoder.h"
#include "common_video/include/video_frame_buffer_pool.h"
#include "ffmpeg_vaapi_decoder.h"

namespace webrtc {

// Decodes H264, H265, VP9 or AV1 on the GPU with VA-API through the system
// FFmpeg (see ffmpeg_vaapi_decoder.h). Outputs the decoded surfaces as
// DMA-BUFs (VaapiSurfaceBuffer) when the driver exports them, else NV12 copies.
class VaapiVideoDecoder : public VideoDecoder {
 public:
  explicit VaapiVideoDecoder(lk_vaapi_codec codec);
  ~VaapiVideoDecoder() override;
  VaapiVideoDecoder(const VaapiVideoDecoder&) = delete;
  VaapiVideoDecoder& operator=(const VaapiVideoDecoder&) = delete;

  bool Configure(const Settings& settings) override;
  int32_t Decode(const EncodedImage& input_image,
                 int64_t render_time_ms) override;
  int32_t RegisterDecodeCompleteCallback(
      DecodedImageCallback* callback) override;
  int32_t Release() override;
  DecoderInfo GetDecoderInfo() const override;

 private:
  // Shares the decoded surface when it is a DMA-BUF, or copies it into a
  // pooled NV12 buffer. Takes `surface`; returns null if the copy fails.
  scoped_refptr<VideoFrameBuffer> Wrap(lk_vaapi_surface* surface);

  const lk_vaapi_codec codec_;
  lk_vaapi_decoder* decoder_ = nullptr;
  DecodedImageCallback* callback_ = nullptr;
  VideoFrameBufferPool buffer_pool_;
  // Decode errors since the last decoded frame.
  int consecutive_errors_ = 0;
};

}  // namespace webrtc

#endif  // WEBRTC_VAAPI_VIDEO_DECODER_H_
