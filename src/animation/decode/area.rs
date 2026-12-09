use gpui_kit::{Bounds, DevicePixels, point, size};

/// A rectangle of canvas pixels, clipped to the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub left: usize,
    pub top: usize,
    pub right: usize,
    pub bottom: usize,
}

impl Area {
    pub fn canvas(width: usize, height: usize) -> Self {
        Self {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        }
    }

    pub fn clipped(left: usize, top: usize, width: usize, height: usize, canvas: Self) -> Self {
        let right = (left + width).min(canvas.right);
        let bottom = (top + height).min(canvas.bottom);
        Self {
            left: left.min(right),
            top: top.min(bottom),
            right,
            bottom,
        }
    }

    pub fn width(self) -> usize {
        self.right - self.left
    }

    fn is_empty(self) -> bool {
        self.left == self.right || self.top == self.bottom
    }

    pub fn join(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    /// Byte ranges of each of this area's rows in a BGRA canvas `stride` pixels wide.
    pub fn rows(self, stride: usize) -> impl Iterator<Item = std::ops::Range<usize>> {
        (self.top..self.bottom)
            .map(move |y| (y * stride + self.left) * 4..(y * stride + self.right) * 4)
    }

    pub fn bounds(self) -> Bounds<DevicePixels> {
        let pixels = |value: usize| DevicePixels(value as i32);
        Bounds::new(
            point(pixels(self.left), pixels(self.top)),
            size(pixels(self.width()), pixels(self.bottom - self.top)),
        )
    }
}
