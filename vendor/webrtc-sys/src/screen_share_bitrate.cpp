#include "livekit/screen_share_bitrate.h"

#include <mutex>
#include <set>
#include <vector>

#include "api/scoped_refptr.h"
#include "api/transport/bitrate_settings.h"

namespace livekit_ffi {

namespace {

// The live connections, owned by their livekit_ffi::PeerConnection, which
// forgets them before releasing them. Guarded with the cap by `mutex`.
// `applying` keeps caps reaching connections in the order they were set; it
// is held while waiting on signaling threads, so forgetting never takes it.
std::mutex applying;
std::mutex mutex;
uint64_t cap_bps = 0;
std::set<webrtc::PeerConnectionInterface*>& connections() {
  static auto* connections = new std::set<webrtc::PeerConnectionInterface*>();
  return *connections;
}

void apply(webrtc::PeerConnectionInterface* connection, uint64_t bps) {
  webrtc::BitrateSettings settings;
  if (bps > 0) {
    settings.max_bitrate_bps = static_cast<int>(bps);
  }
  // Settings left unset lift the limits set before.
  connection->SetBitrate(settings);
}

}  // namespace

void track_peer_connection(webrtc::PeerConnectionInterface* peer_connection) {
  std::lock_guard<std::mutex> order(applying);
  uint64_t bps;
  {
    std::lock_guard<std::mutex> lock(mutex);
    connections().insert(peer_connection);
    bps = cap_bps;
  }
  if (bps > 0) {
    apply(peer_connection, bps);
  }
}

void forget_peer_connection(webrtc::PeerConnectionInterface* peer_connection) {
  std::lock_guard<std::mutex> lock(mutex);
  connections().erase(peer_connection);
}

std::vector<webrtc::scoped_refptr<webrtc::PeerConnectionInterface>>
live_peer_connections() {
  std::lock_guard<std::mutex> lock(mutex);
  return {connections().begin(), connections().end()};
}

}  // namespace livekit_ffi

extern "C" void livekit_ffi_set_screen_share_bitrate(uint64_t bps) {
  std::lock_guard<std::mutex> order(livekit_ffi::applying);
  std::vector<webrtc::scoped_refptr<webrtc::PeerConnectionInterface>> live;
  {
    std::lock_guard<std::mutex> lock(livekit_ffi::mutex);
    livekit_ffi::cap_bps = bps;
    live.assign(livekit_ffi::connections().begin(),
                livekit_ffi::connections().end());
  }
  // Outside the lock: each call waits for the connection's signaling thread.
  // The references keep a connection forgotten meanwhile alive until then.
  for (auto& connection : live) {
    livekit_ffi::apply(connection.get(), bps);
  }
}
