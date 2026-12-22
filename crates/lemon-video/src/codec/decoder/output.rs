use std::collections::VecDeque;
use std::str::FromStr as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer_video as gst_video;

use super::DecodedVideoFrame;
use crate::codec::dmabuf::{extract_dmabuf_frame, parse_drm_modifier};
use crate::frame::{ColorMatrix, Colorimetry};

const ROLLBACK_WINDOW_NS: u64 = 2_000_000_000;
const MAX_AGE: Duration = Duration::from_millis(250);

#[derive(Clone, Copy)]
pub(super) struct Submission {
    pub pts: u64,
    pub pushed: Instant,
    pub received: Instant,
}

pub(super) type InFlight = Arc<Mutex<VecDeque<Submission>>>;

struct Format {
    caps: gst::Caps,
    width: u32,
    height: u32,
    colorimetry: Colorimetry,
    modifier: Option<u64>,
}

pub(super) struct Output {
    zero_copy: bool,
    in_flight: InFlight,
    last_pts: Option<u64>,
    format: Option<Format>,
}

impl Output {
    pub fn new(zero_copy: bool, in_flight: InFlight) -> Self {
        Self {
            zero_copy,
            in_flight,
            last_pts: None,
            format: None,
        }
    }

    pub fn finish(&mut self, sample: gst::Sample) -> Option<DecodedVideoFrame> {
        let pts = sample
            .buffer()
            .and_then(gst::BufferRef::pts)
            .map(gst::ClockTime::nseconds);
        if self.went_back(pts) {
            return None;
        }
        let submission = self.submission(pts);
        let age = submission.map(|it| it.received.elapsed());
        let remaining = MAX_AGE.checked_sub(age.unwrap_or_default())?;

        let zero_copy = self.zero_copy;
        let caps = sample.caps()?;
        let known = self.format.take();
        let format = match known.filter(|known| known.caps.as_ptr() == caps.as_ptr()) {
            Some(known) => known,
            None => Format::read(caps, zero_copy)?,
        };
        let format = self.format.insert(format);

        let dmabuf = format.modifier.and_then(|modifier| {
            extract_dmabuf_frame(&sample, modifier, format.width, format.height)
        });
        if let Some(frame) = &dmabuf
            && !frame.wait_readable(remaining)
        {
            return None;
        }
        Some(DecodedVideoFrame {
            width: format.width,
            height: format.height,
            colorimetry: format.colorimetry,
            pts_ns: pts,
            dmabuf,
            decode_time: submission.map(|it| it.pushed.elapsed()).unwrap_or_default(),
            sample,
        })
    }

    fn went_back(&mut self, pts: Option<u64>) -> bool {
        let Some(pts) = pts else {
            return false;
        };
        if let Some(last) = self.last_pts
            && pts < last
            && last - pts < ROLLBACK_WINDOW_NS
        {
            return true;
        }
        self.last_pts = Some(pts);
        false
    }

    fn submission(&self, pts: Option<u64>) -> Option<Submission> {
        let mut queue = self.in_flight.lock().ok()?;
        if let Some(pts) = pts {
            while queue.front().is_some_and(|it| it.pts < pts) {
                queue.pop_front();
            }
            if queue.front()?.pts != pts {
                return None;
            }
        }
        queue.pop_front()
    }
}

impl Format {
    fn read(caps: &gst::CapsRef, zero_copy: bool) -> Option<Self> {
        let structure = caps.structure(0)?;
        let size = |name| {
            let size = u32::try_from(structure.get::<i32>(name).ok()?).ok()?;
            (size > 0).then_some(size)
        };
        let (width, height) = (size("width")?, size("height")?);
        Some(Self {
            caps: caps.to_owned(),
            width,
            height,
            colorimetry: colorimetry(structure, height),
            modifier: zero_copy.then(|| parse_drm_modifier(structure)).flatten(),
        })
    }
}

fn colorimetry(structure: &gst::StructureRef, height: u32) -> Colorimetry {
    let default = Colorimetry::default_for_height(height);
    let Ok(raw) = structure.get::<&str>("colorimetry") else {
        return default;
    };
    let Ok(parsed) = gst_video::VideoColorimetry::from_str(raw) else {
        return default;
    };
    let matrix = match parsed.matrix() {
        gst_video::VideoColorMatrix::Bt709 => ColorMatrix::Bt709,
        gst_video::VideoColorMatrix::Bt601
        | gst_video::VideoColorMatrix::Fcc
        | gst_video::VideoColorMatrix::Smpte240m => ColorMatrix::Bt601,
        _ => default.matrix,
    };
    let full_range = match parsed.range() {
        gst_video::VideoColorRange::Range0_255 => true,
        gst_video::VideoColorRange::Range16_235 => false,
        _ => default.full_range,
    };
    Colorimetry { matrix, full_range }
}
