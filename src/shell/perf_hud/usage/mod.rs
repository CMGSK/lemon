mod counters;

pub(super) use self::counters::Counters;

const ENOUGH_FRAMES: u64 = 30;

#[derive(Default)]
pub(super) struct Usage {
    before: Option<(Counters, u64)>,
    gauges: [Gauge; 8],
}

#[derive(Clone, Copy)]
pub(super) enum Unit {
    Percent,
    Mebibytes,
    Milliseconds,
}

#[derive(Default)]
pub(super) struct Gauge {
    now: Option<f64>,
    peak: f64,
    sum: f64,
    readings: u32,
}

pub(super) struct Reading {
    pub label: &'static str,
    pub now: Option<String>,
    pub average: String,
    pub peak: String,
}

const METERS: [(&str, Unit); 8] = [
    ("CPU, of one core", Unit::Percent),
    ("Memory", Unit::Mebibytes),
    ("GPU drawing", Unit::Percent),
    ("GPU compute", Unit::Percent),
    ("GPU video", Unit::Percent),
    ("GPU time a frame", Unit::Milliseconds),
    ("GPU memory", Unit::Mebibytes),
    ("GPU, all programs", Unit::Percent),
];

impl Usage {
    pub fn record(&mut self, now: Counters, frames: u64) {
        if let Some((before, frames_before)) = &self.before {
            let values = measure(before, &now, frames.saturating_sub(*frames_before));
            for (gauge, value) in self.gauges.iter_mut().zip(values) {
                gauge.record(value);
            }
        }
        self.before = Some((now, frames));
    }

    pub fn readings(&self) -> impl Iterator<Item = Reading> {
        METERS
            .into_iter()
            .zip(&self.gauges)
            .filter(|(_, gauge)| gauge.peak > 0.)
            .map(|((label, unit), gauge)| Reading {
                label,
                now: gauge.now.map(|now| unit.show(now)),
                average: unit.show(gauge.sum / f64::from(gauge.readings)),
                peak: unit.show(gauge.peak),
            })
    }
}

impl Gauge {
    fn record(&mut self, value: Option<f64>) {
        self.now = value;
        if let Some(value) = value {
            self.peak = self.peak.max(value);
            self.sum += value;
            self.readings += 1;
        }
    }
}

impl Unit {
    fn show(self, value: f64) -> String {
        match self {
            Self::Percent => format!("{value:.0} %"),
            Self::Mebibytes => format!("{value:.0} MB"),
            Self::Milliseconds => format!("{value:.2} ms"),
        }
    }
}

fn measure(before: &Counters, now: &Counters, frames: u64) -> [Option<f64>; 8] {
    let seconds = now.at.duration_since(before.at).as_secs_f64();
    let cpu = before.cpu_seconds.zip(now.cpu_seconds);
    let gpu = before.gpu.as_ref().zip(now.gpu.as_ref());
    let spent = |counter: fn(&counters::Gpu) -> u64| {
        gpu.map(|(before, now)| counter(now).saturating_sub(counter(before)) as f64 / 1e9)
    };
    let percent = |spent: f64| spent / seconds * 100.;
    let drawing = spent(|gpu| gpu.drawing_ns);
    [
        cpu.map(|(before, now)| percent(now - before)),
        now.memory_kib.map(mebibytes),
        drawing.map(percent),
        spent(|gpu| gpu.compute_ns).map(percent),
        spent(|gpu| gpu.video_ns).map(percent),
        drawing
            .filter(|_| frames >= ENOUGH_FRAMES)
            .map(|spent| spent * 1e3 / frames as f64),
        gpu.map(|(_, now)| mebibytes(now.memory_kib)),
        gpu.and_then(|(_, now)| now.card_percent),
    ]
}

fn mebibytes(kib: u64) -> f64 {
    kib as f64 / 1024.
}
