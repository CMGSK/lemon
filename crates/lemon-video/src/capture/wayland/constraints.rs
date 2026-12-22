use crate::capture::cpu::PixelFormat;
use crate::capture::fourcc;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Constraints {
    pub width: u32,
    pub height: u32,
    pub memory: Vec<(PixelFormat, u32)>,
    pub device: Option<u64>,
    pub gpu: Vec<(PixelFormat, Vec<u64>)>,
}

impl Constraints {
    pub fn offer_memory(&mut self, shm_format: u32) {
        // wl_shm numbers its two basic formats itself and uses the DRM code for the rest.
        let pixels = match shm_format {
            0 => Some(PixelFormat::Bgra),
            1 => Some(PixelFormat::Bgrx),
            code => fourcc::pixels(code),
        };
        self.memory
            .extend(pixels.map(|pixels| (pixels, shm_format)));
    }

    pub fn offer_gpu(&mut self, format: u32, modifiers: &[u8]) {
        if let Some(pixels) = fourcc::pixels(format) {
            let modifiers = modifiers
                .as_chunks::<8>()
                .0
                .iter()
                .map(|modifier| u64::from_ne_bytes(*modifier))
                .collect();
            self.gpu.push((pixels, modifiers));
        }
    }

    pub fn shared_layouts(
        &self,
        layouts: &[(PixelFormat, Vec<u64>)],
    ) -> Vec<(PixelFormat, Vec<u64>)> {
        layouts
            .iter()
            .filter_map(|(pixels, readable)| {
                let (_, offered) = self.gpu.iter().find(|(offered, _)| offered == pixels)?;
                let shared: Vec<_> = readable
                    .iter()
                    .copied()
                    .filter(|modifier| offered.contains(modifier))
                    .collect();
                (!shared.is_empty()).then_some((*pixels, shared))
            })
            .collect()
    }
}
