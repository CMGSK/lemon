pub(super) const UNKNOWN: &str = "—";

pub(super) fn known(value: Option<String>) -> String {
    value.unwrap_or_else(|| UNKNOWN.to_owned())
}

pub(super) fn resolution((width, height): (u32, u32)) -> String {
    format!("{width}×{height}")
}

pub(super) fn bitrate(bits_per_second: f64) -> String {
    if bits_per_second >= 1e6 {
        format!("{:.2} Mbps", bits_per_second / 1e6)
    } else {
        format!("{:.0} kbps", bits_per_second / 1e3)
    }
}

pub(super) fn ms(value: f64) -> String {
    format!("{value:.1} ms")
}

pub(super) fn yes_no(value: bool) -> String {
    if value { "yes" } else { "no" }.to_owned()
}

pub(super) fn lost(packets: i64, percent: Option<f64>) -> String {
    match percent {
        Some(percent) => format!("{packets} ({percent:.2}%)"),
        None => packets.to_string(),
    }
}
