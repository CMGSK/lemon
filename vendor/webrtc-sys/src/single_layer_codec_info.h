/*
 * Copyright 2026 LiveKit, Inc.
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

#ifndef WEBRTC_SINGLE_LAYER_CODEC_INFO_H_
#define WEBRTC_SINGLE_LAYER_CODEC_INFO_H_

#include "api/video/video_codec_type.h"
#include "modules/video_coding/include/video_codec_interface.h"
#include "modules/video_coding/svc/scalable_video_controller_no_layering.h"

namespace livekit {

/// Describes one frame of a single-layer stream (one spatial and one temporal
/// layer, each frame referencing the one before) to the RTP packetizer.
/// `av1_svc_controller` tracks AV1's dependency structure across frames.
void FillSingleLayerCodecSpecific(
    webrtc::CodecSpecificInfo* codec_info,
    webrtc::VideoCodecType codec_type,
    int width,
    int height,
    bool keyframe,
    webrtc::ScalableVideoControllerNoLayering* av1_svc_controller);

}  // namespace livekit

#endif  // WEBRTC_SINGLE_LAYER_CODEC_INFO_H_
