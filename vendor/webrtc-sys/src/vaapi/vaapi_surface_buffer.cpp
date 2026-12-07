#include "vaapi_surface_buffer.h"

#include "api/video/i420_buffer.h"
#include "libyuv/convert.h"

namespace webrtc {

namespace {

int Width(const lk_vaapi_surface* surface) {
  return lk_vaapi_surface_dmabuf(surface)->width;
}

int Height(const lk_vaapi_surface* surface) {
  return lk_vaapi_surface_dmabuf(surface)->height;
}

int LumaFd(const lk_vaapi_surface* surface) {
  return lk_vaapi_surface_dmabuf(surface)->planes[0].fd;
}

}  // namespace

VaapiSurfaceBuffer::VaapiSurfaceBuffer(lk_vaapi_surface* surface)
    : livekit::DmaBufVideoFrameBuffer(LumaFd(surface),
                                      Width(surface),
                                      Height(surface),
                                      livekit::DmaBufPixelFormat::kNV12),
      surface_(surface) {}

VaapiSurfaceBuffer::~VaapiSurfaceBuffer() {
  lk_vaapi_surface_release(surface_);
}

VaapiSurfaceBuffer* VaapiSurfaceBuffer::FromNative(VideoFrameBuffer* buffer) {
  return dynamic_cast<VaapiSurfaceBuffer*>(
      livekit::DmaBufVideoFrameBuffer::FromNative(buffer));
}

scoped_refptr<I420BufferInterface> VaapiSurfaceBuffer::ToI420() {
  scoped_refptr<I420Buffer> i420 = I420Buffer::Create(width(), height());
  bool read = lk_vaapi_surface_read(
      surface_,
      [](void* context, const lk_vaapi_frame* frame) {
        auto* i420 = static_cast<I420Buffer*>(context);
        libyuv::NV12ToI420(frame->y, frame->stride_y, frame->uv,
                           frame->stride_uv, i420->MutableDataY(),
                           i420->StrideY(), i420->MutableDataU(),
                           i420->StrideU(), i420->MutableDataV(),
                           i420->StrideV(), frame->width, frame->height);
      },
      i420.get());
  return read ? i420 : nullptr;
}

scoped_refptr<VideoFrameBuffer> VaapiSurfaceBuffer::CropAndScale(
    int offset_x,
    int offset_y,
    int crop_width,
    int crop_height,
    int scaled_width,
    int scaled_height) {
  // DmaBufVideoFrameBuffer ignores the crop, which suits an encoder input,
  // not a decoded frame: crop and scale a copy instead.
  return VideoFrameBuffer::CropAndScale(offset_x, offset_y, crop_width,
                                        crop_height, scaled_width,
                                        scaled_height);
}

}  // namespace webrtc
