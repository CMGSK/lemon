use gpui_kit::Global;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sound {
    pub level: f32,
    pub muted: bool,
}

const RESTORED: f32 = 0.5;

impl Default for Sound {
    fn default() -> Self {
        Self {
            level: 1.,
            muted: false,
        }
    }
}

impl Global for Sound {}

impl Sound {
    pub fn audible(self) -> bool {
        !self.muted && self.level > 0.
    }

    pub fn at(self, level: f32) -> Self {
        Self {
            level: level.clamp(0., 1.),
            muted: false,
        }
    }

    pub fn toggled(self) -> Self {
        match self.audible() {
            true => Self {
                muted: true,
                ..self
            },
            false => Self {
                level: if self.level > 0. {
                    self.level
                } else {
                    RESTORED
                },
                muted: false,
            },
        }
    }

    pub fn gain(self) -> f64 {
        match self.muted {
            true => 0.,
            false => f64::from(self.level).powi(3),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliding_unmutes() {
        let muted = Sound {
            level: 0.8,
            muted: true,
        };
        assert_eq!(
            muted.at(0.3),
            Sound {
                level: 0.3,
                muted: false
            }
        );
    }

    #[test]
    fn unmuting_silence_restores_a_level() {
        let silent = Sound::default().at(0.);
        assert!(!silent.audible());
        assert_eq!(silent.toggled().level, RESTORED);
        assert!(silent.toggled().audible());
    }

    #[test]
    fn muting_keeps_the_level() {
        let muted = Sound::default().at(0.6).toggled();
        assert!(muted.muted);
        assert_eq!(muted.level, 0.6);
        assert_eq!(muted.gain(), 0.);
        assert_eq!(muted.toggled().level, 0.6);
    }
}
