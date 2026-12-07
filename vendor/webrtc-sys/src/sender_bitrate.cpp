#include "livekit/sender_bitrate.h"

#include <string>

#include "api/rtp_parameters.h"
#include "api/rtp_sender_interface.h"
#include "livekit/screen_share_bitrate.h"

extern "C" bool livekit_ffi_set_sender_max_bitrate(const uint8_t* id,
                                                   size_t id_len,
                                                   uint64_t bps) {
  const std::string track_id(reinterpret_cast<const char*>(id), id_len);
  bool applied = false;
  // Senders and connections are held only for this call; each call below
  // waits for the connection's signaling thread.
  for (auto& connection : livekit_ffi::live_peer_connections()) {
    for (auto& sender : connection->GetSenders()) {
      auto track = sender->track();
      if (!track || track->id() != track_id) {
        continue;
      }
      webrtc::RtpParameters parameters = sender->GetParameters();
      for (auto& encoding : parameters.encodings) {
        if (bps > 0) {
          encoding.max_bitrate_bps = static_cast<int>(bps);
        } else {
          encoding.max_bitrate_bps.reset();
        }
      }
      applied |= !parameters.encodings.empty() &&
                 sender->SetParameters(parameters).ok();
    }
  }
  return applied;
}
