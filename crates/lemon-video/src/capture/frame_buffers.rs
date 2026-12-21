//! The memory of captured frames, used again once a frame is done with.
//!
//! A frame is megabytes, which the allocator would hand back to the system
//! after each one, and then every page of the next would fault in again.

use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, PoisonError};

use bytes::Bytes;

/// How many finished frames wait to be used again, which covers the one being
/// captured while the encoder and the preview still hold theirs.
const MAX_SPARE: usize = 3;

type Spare = Arc<Mutex<Vec<Vec<u8>>>>;

#[derive(Default)]
pub struct FrameBuffers {
    spare: Spare,
}

impl FrameBuffers {
    /// A buffer of `len` bytes, holding whatever was last written to it.
    pub fn take(&self, len: usize) -> FrameBuffer {
        let mut spare = self.spare.lock().unwrap_or_else(PoisonError::into_inner);
        // The capture has changed size, so the old ones fit nothing.
        spare.retain(|bytes| bytes.len() == len);
        let bytes = spare.pop();
        drop(spare);
        FrameBuffer {
            bytes: bytes.unwrap_or_else(|| vec![0; len]),
            spare: self.spare.clone(),
        }
    }
}

pub struct FrameBuffer {
    bytes: Vec<u8>,
    spare: Spare,
}

impl FrameBuffer {
    /// The finished frame. Its memory is spare again when the last clone drops.
    pub fn freeze(self) -> Bytes {
        Bytes::from_owner(self)
    }
}

impl AsRef<[u8]> for FrameBuffer {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

impl Deref for FrameBuffer {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes
    }
}

impl DerefMut for FrameBuffer {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }
}

impl Drop for FrameBuffer {
    fn drop(&mut self) {
        let mut spare = self.spare.lock().unwrap_or_else(PoisonError::into_inner);
        if spare.len() < MAX_SPARE {
            spare.push(std::mem::take(&mut self.bytes));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_is_used_again_only_after_the_last_clone_drops() {
        let buffers = FrameBuffers::default();
        let frame = buffers.take(64).freeze();
        let address = frame.as_ptr();
        let encoding = frame.clone();
        drop(frame);

        assert_ne!(buffers.take(64).as_ptr(), address);
        drop(encoding);
        let mut spares = [buffers.take(64), buffers.take(64)];
        assert!(spares.iter_mut().any(|spare| spare.as_ptr() == address));
    }

    #[test]
    fn a_new_frame_size_gets_buffers_of_that_size() {
        let buffers = FrameBuffers::default();
        drop(buffers.take(64));
        assert_eq!(buffers.take(16).len(), 16);
        assert_eq!(buffers.take(64).len(), 64);
    }
}
