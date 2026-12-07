//! What the VA-API VP9/AV1 encoder can do on this machine, and how many are
//! open, for tests.

#[cfg(lk_vaapi_decoder)]
unsafe extern "C" {
    fn lk_vaapi_encode_probe() -> u32;
    fn lk_vaapi_encoder_count() -> usize;
}

/// Whether the GPU encodes `codec` ("VP9" or "AV1") through VA-API.
pub fn encodes_on_gpu(codec: &str) -> bool {
    // Bit positions are lk_vaapi_codec values.
    let bit = match codec.to_ascii_uppercase().as_str() {
        "VP9" => 2,
        "AV1" => 3,
        _ => return false,
    };
    #[cfg(lk_vaapi_decoder)]
    {
        // SAFETY: probes once under pthread_once and returns a bit set.
        let codecs = unsafe { lk_vaapi_encode_probe() };
        codecs & (1 << bit) != 0
    }
    #[cfg(not(lk_vaapi_decoder))]
    {
        let _ = bit;
        false
    }
}

/// Open VA-API encoders.
pub fn open_encoders() -> usize {
    #[cfg(lk_vaapi_decoder)]
    {
        // SAFETY: reads an atomic counter.
        unsafe { lk_vaapi_encoder_count() }
    }
    #[cfg(not(lk_vaapi_decoder))]
    0
}
