#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Turn {
    #[default]
    Normal,
    Quarter,
    Half,
    ThreeQuarters,
    Flipped,
    FlippedQuarter,
    FlippedHalf,
    FlippedThreeQuarters,
}

impl Turn {
    pub fn upright(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Self::Normal | Self::Half | Self::Flipped | Self::FlippedHalf => (width, height),
            _ => (height, width),
        }
    }

    pub fn undone_by(self) -> &'static str {
        match self {
            Self::Normal => "identity",
            Self::Quarter => "90r",
            Self::Half => "180",
            Self::ThreeQuarters => "90l",
            Self::Flipped => "horiz",
            Self::FlippedQuarter => "ul-lr",
            Self::FlippedHalf => "vert",
            Self::FlippedThreeQuarters => "ur-ll",
        }
    }

    pub fn undo(self, pixels: &[u8], stride: usize, width: u32, height: u32) -> Vec<u8> {
        let (wide, high) = self.upright(width, height);
        let (wide, high) = (wide as usize, high as usize);
        let mut upright = Vec::with_capacity(wide * high * 4);
        for y in 0..high {
            for x in 0..wide {
                let (left, down) = (wide - 1 - x, high - 1 - y);
                let (column, row) = match self {
                    Self::Normal => (x, y),
                    Self::Quarter => (y, left),
                    Self::Half => (left, down),
                    Self::ThreeQuarters => (down, x),
                    Self::Flipped => (left, y),
                    Self::FlippedQuarter => (y, x),
                    Self::FlippedHalf => (x, down),
                    Self::FlippedThreeQuarters => (down, left),
                };
                let at = row * stride + column * 4;
                upright.extend_from_slice(&pixels[at..at + 4]);
            }
        }
        upright
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_turn_is_undone() {
        // A picture that reads "abc" over "def" once it is upright.
        for (turn, sent, width, height) in [
            (Turn::Normal, "abcdef", 3, 2),
            (Turn::Quarter, "cfbead", 2, 3),
            (Turn::Half, "fedcba", 3, 2),
            (Turn::ThreeQuarters, "daebfc", 2, 3),
            (Turn::Flipped, "cbafed", 3, 2),
            (Turn::FlippedQuarter, "adbecf", 2, 3),
            (Turn::FlippedHalf, "defabc", 3, 2),
            (Turn::FlippedThreeQuarters, "fcebda", 2, 3),
        ] {
            let pixels: Vec<u8> = sent.bytes().flat_map(|letter| [letter; 4]).collect();

            let upright = turn.undo(&pixels, width as usize * 4, width, height);

            let read: Vec<u8> = upright.chunks(4).map(|pixel| pixel[0]).collect();
            assert_eq!(read, b"abcdef", "{turn:?}");
            assert_eq!(turn.upright(width, height), (3, 2), "{turn:?}");
        }
    }
}
