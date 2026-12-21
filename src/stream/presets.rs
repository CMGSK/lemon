use crate::settings::AppSettings;
use crate::stream::share_caps::{Block, Caps};
use lemon_components::choice::Segmented;
use lemon_video::{FrameRate, Resolution, StreamQuality};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Smooth,
    Balanced,
    Sharp,
    Max,
}

impl Preset {
    pub const ALL: [Self; 4] = [Self::Smooth, Self::Balanced, Self::Sharp, Self::Max];

    pub fn name(self) -> &'static str {
        match self {
            Self::Smooth => "Smooth",
            Self::Balanced => "Balanced",
            Self::Sharp => "Sharp",
            Self::Max => "Max",
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Self::Smooth => "720p · 60 fps",
            Self::Balanced => "1080p · 60 fps",
            Self::Sharp => "Source · 30 fps",
            Self::Max => "Source · 120 fps",
        }
    }

    fn pair(self) -> (Resolution, FrameRate) {
        match self {
            Self::Smooth => (Resolution::P720, FrameRate::Fps60),
            Self::Balanced => (Resolution::P1080, FrameRate::Fps60),
            Self::Sharp => (Resolution::Source, FrameRate::Fps30),
            Self::Max => (Resolution::Source, FrameRate::Fps120),
        }
    }

    pub fn apply(self, quality: StreamQuality) -> StreamQuality {
        let (resolution, frame_rate) = self.pair();
        StreamQuality {
            resolution,
            frame_rate,
            ..quality
        }
    }

    pub fn of(quality: StreamQuality) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|preset| preset.pair() == (quality.resolution, quality.frame_rate))
    }
}

pub fn picker(shown: StreamQuality, caps: Caps) -> Segmented<Preset> {
    Segmented::new(
        "stream-preset",
        Preset::ALL.map(|preset| (preset, preset.name())),
        Preset::of(shown),
    )
    .blocked(move |preset| caps.block(preset.apply(shown)).map(Block::reason))
    .tips(|preset| Some(preset.detail()))
    .full_width()
    .on_select(|preset, _, cx| {
        AppSettings::update(cx, |s| s.stream = preset.apply(s.stream));
    })
}

#[cfg(test)]
mod tests {
    use super::Preset;
    use lemon_video::{FrameRate, Resolution, StreamQuality};

    #[test]
    fn a_preset_is_found_from_the_quality_it_sets() {
        for preset in Preset::ALL {
            let quality = preset.apply(StreamQuality::default());
            assert_eq!(Preset::of(quality), Some(preset));
        }
    }

    #[test]
    fn a_custom_pair_matches_no_preset() {
        let quality = StreamQuality {
            resolution: Resolution::P480,
            frame_rate: FrameRate::Fps15,
            ..StreamQuality::default()
        };
        assert_eq!(Preset::of(quality), None);
    }

    #[test]
    fn a_preset_leaves_the_encoder_alone() {
        let quality = StreamQuality::default();
        assert_eq!(Preset::Max.apply(quality).encoder, quality.encoder);
    }
}
