#ifndef WEBRTC_VAAPI_RATE_POLICY_H_
#define WEBRTC_VAAPI_RATE_POLICY_H_

#include <cstdint>
#include <cstdlib>

namespace webrtc {

// FFmpeg's VA-API encoders take their bitrate only when they are opened, so
// following a new target means reopening the encoder, which costs a
// keyframe. Decides when a target has been far enough from the configured
// rate, for long enough, to be worth that keyframe. WebRTC's frame dropper
// covers the overshoot in between.
//
// A screen share rarely uses its whole target, so the estimate wanders with
// it; following every swing sent a keyframe every few seconds, and each one
// queued in the pacer long enough to freeze the viewer.
class VaapiRatePolicy {
 public:
  void Configured(int64_t bps) {
    configured_bps_ = bps;
    away_ = 0;
  }

  int64_t configured_bps() const { return configured_bps_; }

  // `keyframe_pending`: the next frame is a keyframe anyway, so reopening
  // costs nothing extra.
  bool ShouldReconfigure(int64_t target_bps,
                         int64_t now_ms,
                         bool keyframe_pending) {
    if (target_bps <= 0 || configured_bps_ <= 0)
      return false;
    const double ratio =
        static_cast<double>(target_bps) / static_cast<double>(configured_bps_);
    if (keyframe_pending)
      return std::abs(ratio - 1.0) > 0.05;

    // Congestion: shed bits once the estimate has stayed low. Recovery:
    // climb once it has stayed high for longer.
    const int away = ratio <= 0.6 ? -1 : ratio >= 1.5 ? 1 : 0;
    if (away != away_) {
      away_ = away;
      away_since_ms_ = now_ms;
    }
    const int64_t hold_ms = away < 0 ? 2000 : 5000;
    return away != 0 && now_ms - away_since_ms_ >= hold_ms;
  }

 private:
  int64_t configured_bps_ = 0;
  // Which side of the configured rate the target is on (-1 below, 1 above,
  // 0 near it), and since when.
  int away_ = 0;
  int64_t away_since_ms_ = 0;
};

}  // namespace webrtc

#endif  // WEBRTC_VAAPI_RATE_POLICY_H_
