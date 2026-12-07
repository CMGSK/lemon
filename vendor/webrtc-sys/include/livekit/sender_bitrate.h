#pragma once

#include <cstddef>
#include <cstdint>

// Sets the most every encoding of the sender of the local track `id` sends,
// in place, on every tracked peer connection; 0 lifts it. Unlike
// republishing, viewers see no pause. Returns whether a sender took it.
extern "C" bool livekit_ffi_set_sender_max_bitrate(const uint8_t* id,
                                                   size_t id_len,
                                                   uint64_t bps);
