#pragma once

#include <cstddef>
#include <memory>

#include "api/audio/audio_processing.h"

namespace livekit_ffi {

// Runs the processor set with livekit_ffi_set_capture_post_processor on the
// microphone, after WebRTC's own processing and before encoding. Without one
// the audio passes through untouched.
std::unique_ptr<webrtc::CustomProcessing> create_capture_post_processing();

}  // namespace livekit_ffi

// Changes 10 ms of the first capture channel in place, on the capture
// thread. Samples are in WebRTC's float range, -32768 to 32767; any other
// channels get a copy of the result.
using livekit_ffi_capture_processor = void (*)(float* samples,
                                               size_t frames,
                                               int sample_rate_hz);

// Sets the processor every call's microphone runs through, or none with
// nullptr.
extern "C" void livekit_ffi_set_capture_post_processor(
    livekit_ffi_capture_processor process);

namespace livekit_ffi {

// Whether microphone tracks created from now on use WebRTC's own noise
// suppression. On unless livekit_ffi_set_builtin_noise_suppression turned it
// off.
bool builtin_noise_suppression();

}  // namespace livekit_ffi

// Turns WebRTC's own noise suppression on or off for microphone tracks
// created from now on, for a processor that suppresses noise itself.
extern "C" void livekit_ffi_set_builtin_noise_suppression(bool enabled);
