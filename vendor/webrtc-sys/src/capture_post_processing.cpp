#include "livekit/capture_post_processing.h"

#include <algorithm>
#include <atomic>
#include <string>

#include "modules/audio_processing/audio_buffer.h"

namespace {

std::atomic<livekit_ffi_capture_processor> processor{nullptr};
std::atomic<bool> noise_suppression{true};

class CapturePostProcessing : public webrtc::CustomProcessing {
 public:
  void Initialize(int sample_rate_hz, int /*num_channels*/) override {
    sample_rate_hz_ = sample_rate_hz;
  }

  void Process(webrtc::AudioBuffer* audio) override {
    auto process = processor.load(std::memory_order_acquire);
    if (process == nullptr || audio->num_channels() == 0) {
      return;
    }
    float* const* channels = audio->channels();
    process(channels[0], audio->num_frames(), sample_rate_hz_);
    for (size_t channel = 1; channel < audio->num_channels(); ++channel) {
      std::copy_n(channels[0], audio->num_frames(), channels[channel]);
    }
  }

  std::string ToString() const override { return "CapturePostProcessing"; }

 private:
  int sample_rate_hz_ = 0;
};

}  // namespace

namespace livekit_ffi {

std::unique_ptr<webrtc::CustomProcessing> create_capture_post_processing() {
  return std::make_unique<CapturePostProcessing>();
}

}  // namespace livekit_ffi

extern "C" void livekit_ffi_set_capture_post_processor(
    livekit_ffi_capture_processor process) {
  processor.store(process, std::memory_order_release);
}

namespace livekit_ffi {

bool builtin_noise_suppression() {
  return noise_suppression.load(std::memory_order_acquire);
}

}  // namespace livekit_ffi

extern "C" void livekit_ffi_set_builtin_noise_suppression(bool enabled) {
  noise_suppression.store(enabled, std::memory_order_release);
}
