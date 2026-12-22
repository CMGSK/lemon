use std::fmt::Write as _;

use gpui_kit::profiler::SerializedLocation;
use gpui_kit::profiler::hang::SerializedHangContributor as Cause;
use hdrhistogram::Histogram;

use super::pacing::{Display, Pacing};
use super::slow_moments::{SlowMoment, SlowMoments, short};
use super::usage::Usage;

pub(super) const NOTHING: &str = "—";

pub(super) fn report(pacing: &Pacing, usage: &Usage, moments: &SlowMoments) -> String {
    let mut text = format!(
        "Lemon {} on {} {}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    for display in pacing.displays() {
        write_display(&mut text, display);
    }
    write_usage(&mut text, usage);
    let kept = moments.iter().count();
    let _ = writeln!(text, "\n{:<24}{}", "Slow moments", moments.count());
    if kept < moments.count() {
        let _ = writeln!(text, "{:<24}the last {kept}", "Listed below");
    }
    for moment in moments.iter() {
        write_moment(&mut text, moment);
    }
    text
}

fn write_display(text: &mut String, display: &Display) {
    let late = &display.late;
    let hertz = display
        .hertz()
        .map_or_else(|| "Unknown".to_owned(), |hertz| format!("{hertz:.0} Hz"));
    let _ = writeln!(
        text,
        "\n{hertz} display, {} frames, {} moving, {} late",
        display.frames(),
        display.moving(),
        late.total(),
    );
    for (cause, count) in late.causes() {
        let _ = writeln!(text, "{:<24}{count:>12}", format!("Late by {cause}"));
    }
    write_row(text, "", ["Typical", "95 % under", "Slowest"]);
    for (label, times) in display.timings() {
        if let Some(times) = spread(times) {
            write_row(text, label, times.each_ref().map(String::as_str));
        }
    }
}

fn write_usage(text: &mut String, usage: &Usage) {
    let mut readings = usage.readings().peekable();
    if readings.peek().is_some() {
        text.push('\n');
        write_row(text, "Lemon uses", ["Average", "Peak", ""]);
    }
    for reading in readings {
        write_row(text, reading.label, [&reading.average, &reading.peak, ""]);
    }
}

fn write_row(text: &mut String, label: &str, values: [&str; 3]) {
    let [first, second, third] = values;
    let row = format!("{label:<24}{first:>12}{second:>12}{third:>12}");
    let _ = writeln!(text, "{}", row.trim_end());
}

pub(super) fn spread(times: &Histogram<u64>) -> Option<[String; 3]> {
    let ms = |nanos: u64| format!("{:.2} ms", nanos as f64 / 1e6);
    (!times.is_empty()).then(|| {
        [
            ms(times.value_at_quantile(0.5)),
            ms(times.value_at_quantile(0.95)),
            ms(times.max()),
        ]
    })
}

fn write_moment(text: &mut String, moment: &SlowMoment) {
    let details = &moment.details;
    let _ = writeln!(text, "\n{}  {}  {}", moment.at, moment.took, moment.cause);
    for cause in &details.contributors {
        let (depth, line) = describe(cause);
        let _ = writeln!(text, "  {:indent$}{line}", "", indent = depth * 2);
    }
    if details.contributors_elided > 0 {
        let _ = writeln!(text, "  and {} shorter", details.contributors_elided);
    }
    if details.small_poll_count > 0 {
        let _ = writeln!(
            text,
            "  {} small tasks, {:.1} ms",
            details.small_poll_count, details.small_poll_total_ms
        );
    }
}

fn describe(cause: &Cause) -> (usize, String) {
    match cause {
        Cause::TaskPoll {
            location,
            duration_ms,
            depth,
            ..
        } => (
            *depth,
            format!("{duration_ms:.1} ms  task {}", place(location)),
        ),
        Cause::Action {
            name,
            duration_ms,
            depth,
            ..
        } => (*depth, format!("{duration_ms:.1} ms  action {name}")),
        Cause::Input {
            input_kind,
            duration_ms,
            depth,
            ..
        } => (*depth, format!("{duration_ms:.1} ms  input {input_kind}")),
        Cause::Draw {
            duration_ms,
            invalidations,
            request_layout_ms,
            prepaint_ms,
            paint_ms,
            depth,
            ..
        } => (
            *depth,
            format!(
                "{duration_ms:.1} ms  draw (render {request_layout_ms:.1}, layout \
                 {prepaint_ms:.1}, paint {paint_ms:.1}) after {invalidations} changes"
            ),
        ),
        Cause::View {
            name,
            phase,
            duration_ms,
            self_ms,
            depth,
            ..
        } => (
            *depth,
            format!(
                "{duration_ms:.1} ms  {} {phase}, {self_ms:.1} ms its own",
                short(name)
            ),
        ),
        Cause::Present {
            duration_ms, depth, ..
        } => (*depth, format!("{duration_ms:.1} ms  present")),
    }
}

fn place(location: &SerializedLocation) -> String {
    let file = location.file.as_ref();
    let file = file
        .split_once("/registry/src/")
        .and_then(|(_, path)| path.split_once('/'))
        .map_or(file, |(_, path)| path);
    format!("{file}:{}", location.line)
}
