//! Fluxer gives servers no color of their own, so each gets a stable hue
//! from its id: the backdrop glow and initials tiles stay the same color
//! across launches.

/// A hue in degrees, from FNV-1a over the id.
pub fn of(id: &str) -> f32 {
    let hash = id.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    (hash % 360) as f32
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_same_id_always_gets_the_same_hue_in_range() {
        assert_eq!(super::of("1234"), super::of("1234"));
        assert!((0. ..360.).contains(&super::of("anything")));
        assert_ne!(super::of("1234"), super::of("1235"));
    }
}
