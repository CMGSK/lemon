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

#include "single_layer_codec_info.h"

#include "api/video_codecs/scalability_mode.h"

namespace livekit {

using webrtc::H264PacketizationMode;
using webrtc::ScalabilityMode;
using webrtc::ScalableVideoController;

void FillSingleLayerCodecSpecific(
    webrtc::CodecSpecificInfo* codec_info,
    webrtc::VideoCodecType codec_type,
    int width,
    int height,
    bool keyframe,
    webrtc::ScalableVideoControllerNoLayering* av1_svc_controller) {
  codec_info->codecType = codec_type;
  codec_info->end_of_picture = true;

  switch (codec_type) {
    case webrtc::kVideoCodecH264:
      codec_info->codecSpecific.H264.packetization_mode =
          H264PacketizationMode::NonInterleaved;
      break;
    case webrtc::kVideoCodecVP8:
      codec_info->codecSpecific.VP8.nonReference = false;
      codec_info->codecSpecific.VP8.temporalIdx = 0;
      codec_info->codecSpecific.VP8.layerSync = false;
      codec_info->codecSpecific.VP8.keyIdx = -1;
      break;
    case webrtc::kVideoCodecVP9:
      codec_info->codecSpecific.VP9.first_frame_in_picture = true;
      codec_info->codecSpecific.VP9.inter_pic_predicted = !keyframe;
      codec_info->codecSpecific.VP9.flexible_mode = false;
      codec_info->codecSpecific.VP9.ss_data_available = keyframe;
      codec_info->codecSpecific.VP9.temporal_idx = 0;
      codec_info->codecSpecific.VP9.temporal_up_switch = true;
      codec_info->codecSpecific.VP9.inter_layer_predicted = false;
      codec_info->codecSpecific.VP9.gof_idx = 0;
      codec_info->codecSpecific.VP9.num_spatial_layers = 1;
      codec_info->codecSpecific.VP9.first_active_layer = 0;
      codec_info->codecSpecific.VP9.spatial_layer_resolution_present = keyframe;
      codec_info->codecSpecific.VP9.width[0] = width;
      codec_info->codecSpecific.VP9.height[0] = height;
      codec_info->codecSpecific.VP9.gof.SetGofInfoVP9(
          webrtc::kTemporalStructureMode1);
      codec_info->codecSpecific.VP9.num_ref_pics = keyframe ? 0 : 1;
      codec_info->codecSpecific.VP9.p_diff[0] = 1;
      break;
    case webrtc::kVideoCodecAV1: {
      codec_info->scalability_mode = ScalabilityMode::kL1T1;
      std::vector<ScalableVideoController::LayerFrameConfig> layer_frames =
          av1_svc_controller->NextFrameConfig(/*restart=*/keyframe);
      if (!layer_frames.empty()) {
        const ScalableVideoController::LayerFrameConfig& layer_frame =
            layer_frames.front();
        codec_info->generic_frame_info =
            av1_svc_controller->OnEncodeDone(layer_frame);
        if (layer_frame.IsKeyframe()) {
          codec_info->template_structure =
              av1_svc_controller->DependencyStructure();
        }
      }
      break;
    }
    default:
      break;
  }
}

}  // namespace livekit
