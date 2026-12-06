#ifndef WEBRTC_VAAPI_SURFACE_BUFFER_H_
#define WEBRTC_VAAPI_SURFACE_BUFFER_H_

#include "ffmpeg_vaapi_surface.h"
#include "livekit/dmabuf_video_frame_buffer.h"

namespace webrtc {

// A decoded or captured frame left in video memory and exported as DMA-BUFs,
// so a renderer can sample it and the VA-API encoder can take it without a
// copy. Its dmabuf_fd() is the luma plane's;
// lk_vaapi_dmabuf_find() maps that fd to the full layout while the buffer
// lives. Holds a reference to the surface until destroyed.
class VaapiSurfaceBuffer : public livekit::DmaBufVideoFrameBuffer {
 public:
  // Takes `surface`, which must have DMA-BUFs.
  explicit VaapiSurfaceBuffer(lk_vaapi_surface* surface);
  ~VaapiSurfaceBuffer() override;
  VaapiSurfaceBuffer(const VaapiSurfaceBuffer&) = delete;
  VaapiSurfaceBuffer& operator=(const VaapiSurfaceBuffer&) = delete;

  // The VaapiSurfaceBuffer behind a native buffer, or nullptr.
  static VaapiSurfaceBuffer* FromNative(VideoFrameBuffer* buffer);

  const lk_vaapi_surface* surface() const { return surface_; }

  // Copies the frame out of video memory.
  scoped_refptr<I420BufferInterface> ToI420() override;
  scoped_refptr<VideoFrameBuffer> CropAndScale(int offset_x,
                                               int offset_y,
                                               int crop_width,
                                               int crop_height,
                                               int scaled_width,
                                               int scaled_height) override;

 private:
  lk_vaapi_surface* const surface_;
};

}  // namespace webrtc

#endif  // WEBRTC_VAAPI_SURFACE_BUFFER_H_
