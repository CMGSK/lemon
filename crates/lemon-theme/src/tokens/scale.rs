use gpui_kit::{AbsoluteLength, Pixels, px};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextSize {
    Micro,
    Caption,
    Body,
    Label,
    Title,
    Heading,
    Display,
}

impl TextSize {
    pub const ALL: [Self; 7] = [
        Self::Micro,
        Self::Caption,
        Self::Body,
        Self::Label,
        Self::Title,
        Self::Heading,
        Self::Display,
    ];

    pub const fn px(self) -> Pixels {
        px(match self {
            Self::Micro => 11.,
            Self::Caption => 12.,
            Self::Body => 13.,
            Self::Label => 14.,
            Self::Title => 16.,
            Self::Heading => 18.,
            Self::Display => 22.,
        })
    }
}

impl From<TextSize> for AbsoluteLength {
    fn from(size: TextSize) -> Self {
        size.px().into()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ControlSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl ControlSize {
    pub const fn height(self) -> Pixels {
        px(match self {
            Self::Small => 26.,
            Self::Medium => 32.,
            Self::Large => 40.,
        })
    }

    pub const fn text(self) -> TextSize {
        match self {
            Self::Small => TextSize::Caption,
            Self::Medium => TextSize::Body,
            Self::Large => TextSize::Label,
        }
    }

    pub const fn padding(self) -> f32 {
        match self {
            Self::Small => 10.,
            Self::Medium => 12.,
            Self::Large => 16.,
        }
    }

    pub const fn gap(self) -> Pixels {
        px(match self {
            Self::Small => 5.,
            Self::Medium | Self::Large => 6.,
        })
    }

    pub const fn icon(self) -> Pixels {
        px(match self {
            Self::Small => 13.,
            Self::Medium => 14.,
            Self::Large => 16.,
        })
    }

    pub const fn lone_icon(self) -> Pixels {
        px(match self {
            Self::Small => 14.,
            Self::Medium => 18.,
            Self::Large => 20.,
        })
    }
}
