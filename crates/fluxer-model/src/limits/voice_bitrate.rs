//! Fluxer's microphone bitrate for a voice channel: the channel's setting,
//! within what the guild's audio features allow.

const MIN: u64 = 8_000;
const DEFAULT: u64 = 64_000;
const STANDARD_MAX: u64 = 96_000;
const BOOSTED_MAX: [(&str, u64); 3] = [
    ("AUDIO_BITRATE_128_KBPS", 128_000),
    ("AUDIO_BITRATE_256_KBPS", 256_000),
    ("AUDIO_BITRATE_384_KBPS", 384_000),
];

/// Bits per second for a channel's `bitrate`, which is unset on older
/// channels.
pub fn voice_bitrate(channel: Option<i64>, guild_features: &[String]) -> u64 {
    let Some(bitrate) = channel.and_then(|bitrate| u64::try_from(bitrate).ok()) else {
        return DEFAULT;
    };
    if bitrate == 0 {
        return DEFAULT;
    }
    let max = BOOSTED_MAX
        .iter()
        .filter(|(feature, _)| guild_features.iter().any(|own| own == feature))
        .map(|&(_, max)| max)
        .fold(STANDARD_MAX, u64::max);
    bitrate.clamp(MIN, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_gets_its_bitrate_within_the_guilds_audio_tier() {
        let boosted = ["AUDIO_BITRATE_256_KBPS".to_owned()];
        assert_eq!(voice_bitrate(None, &[]), 64_000);
        assert_eq!(voice_bitrate(Some(0), &[]), 64_000);
        assert_eq!(voice_bitrate(Some(-5), &[]), 64_000);
        assert_eq!(voice_bitrate(Some(1_000), &[]), 8_000);
        assert_eq!(voice_bitrate(Some(80_000), &[]), 80_000);
        assert_eq!(voice_bitrate(Some(384_000), &[]), 96_000);
        assert_eq!(voice_bitrate(Some(384_000), &boosted), 256_000);
    }
}
