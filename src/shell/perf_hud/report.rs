use std::fmt::Write as _;

use gpui_kit::profiler::SerializedLocation;
use gpui_kit::profiler::hang::SerializedHangContributor as Cause;

use super::slow_moments::{SlowMoment, SlowMoments, short};

pub(super) fn report(measured: &[(&str, &str)], moments: &SlowMoments) -> String {
    let mut text = format!(
        "Lemon {} on {} {}\n\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    for (label, value) in measured {
        let _ = writeln!(text, "{label:<24}{value}");
    }
    let kept = moments.iter().count();
    let _ = writeln!(text, "{:<24}{}", "Slow moments", moments.count());
    if kept < moments.count() {
        let _ = writeln!(text, "{:<24}the last {kept}", "Listed below");
    }
    for moment in moments.iter() {
        write_moment(&mut text, moment);
    }
    text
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
