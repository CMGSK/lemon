// Copyright 2025 LiveKit, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#[cfg(target_os = "android")]
pub mod android;
pub mod apm;
pub mod audio_device_controller;
pub mod audio_mixer;
pub mod audio_resampler;
pub mod audio_track;
pub mod candidate;
pub mod capture_post_processing;
pub mod data_channel;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub mod desktop_capturer;
pub mod frame_cryptor;
pub mod helper;
pub mod jsep;
pub mod media_stream;
pub mod media_stream_track;
pub mod packet_trailer;
pub mod peer_connection;
pub mod peer_connection_factory;
pub mod prohibit_libsrtp_initialization;
pub mod rtc_error;
pub mod rtp_parameters;
pub mod rtp_receiver;
pub mod rtp_sender;
pub mod rtp_transceiver;
pub mod video_frame;
pub mod video_frame_buffer;
pub mod vaapi_capture;
pub mod vaapi_dmabuf;
pub mod vaapi_encoder;
pub mod video_track;
pub mod webrtc;
pub mod yuv_helper;

pub const MEDIA_TYPE_VIDEO: &str = "video";
pub const MEDIA_TYPE_AUDIO: &str = "audio";
pub const MEDIA_TYPE_DATA: &str = "data";

macro_rules! impl_thread_safety {
    ($obj:ty, Send) => {
        unsafe impl Send for $obj {}
    };

    ($obj:ty, Send + Sync) => {
        unsafe impl Send for $obj {}
        unsafe impl Sync for $obj {}
    };
}

pub(crate) use impl_thread_safety;

unsafe extern "C" {
    fn livekit_ffi_set_audio_track_volume(id: *const u8, id_len: usize, volume: f64);
    fn livekit_ffi_set_screen_share_bitrate(bps: u64);
    fn livekit_ffi_set_sender_max_bitrate(id: *const u8, id_len: usize, bps: u64) -> bool;
}

/// Sets how loud a received audio track plays, from 0 for silent to 10, by
/// the id of its `MediaStreamTrack`. A track that is gone is skipped.
pub fn set_audio_track_volume(id: &str, volume: f64) {
    // SAFETY: the id is read during the call only.
    unsafe { livekit_ffi_set_audio_track_volume(id.as_ptr(), id.len(), volume.clamp(0.0, 10.0)) }
}

/// Caps the send bandwidth of every peer connection, live and new, while a
/// screen share is live, or lifts the cap with `None`.
///
/// Holds WebRTC's bandwidth estimate at `bps` while the screen is calm, so it
/// is ready when the screen gets busy. Set it to the share's bitrate plus room
/// for the audio.
pub fn set_screen_share_bitrate(bps: Option<u64>) {
    // SAFETY: takes a plain number.
    unsafe { livekit_ffi_set_screen_share_bitrate(bps.unwrap_or(0)) }
}

/// Sets the most the sender of the local track `id` (its `MediaStreamTrack`
/// id) sends, without republishing, or lifts it with `None`. Returns whether
/// a published sender took it.
pub fn set_sender_max_bitrate(id: &str, bps: Option<u64>) -> bool {
    // SAFETY: the id is read during the call only.
    unsafe { livekit_ffi_set_sender_max_bitrate(id.as_ptr(), id.len(), bps.unwrap_or(0)) }
}
