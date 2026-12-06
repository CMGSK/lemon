#pragma once

#include <cstdint>

#include "api/peer_connection_interface.h"

namespace livekit_ffi {

// Applies the screen share's cap to the connection, and to it again whenever
// the cap changes, until forget_peer_connection. The connection's owner calls
// both and must outlive the call to forget.
void track_peer_connection(webrtc::PeerConnectionInterface* peer_connection);
void forget_peer_connection(webrtc::PeerConnectionInterface* peer_connection);

}  // namespace livekit_ffi

// Sets the send bandwidth of every peer connection, live and new, to at most
// `bps` while a screen share is live; 0 lifts the limit. Measured on a
// calm 1440p share: without it the estimate sat near 5 Mbps after a keyframe
// burst, so a busy screen then waited seconds for bandwidth; with it the
// estimate holds at `bps`.
extern "C" void livekit_ffi_set_screen_share_bitrate(uint64_t bps);
