//! How a `<t:unix:style>` tag reads, in the reader's time zone.

use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::markdown::TimestampStyle;

/// The tag's time as its style shows it, or `None` past what a calendar holds.
pub fn format(unix: i64, style: TimestampStyle, now: Timestamp, zone: &TimeZone) -> Option<String> {
    let time = Timestamp::from_second(unix).ok()?;
    let pattern = match style {
        TimestampStyle::Relative => return Some(relative(time, now)),
        TimestampStyle::ShortTime => "%H:%M",
        TimestampStyle::LongTime => "%H:%M:%S",
        TimestampStyle::ShortDate => "%d/%m/%Y",
        TimestampStyle::LongDate => "%B %-d, %Y",
        TimestampStyle::ShortDateTime => "%B %-d, %Y %H:%M",
        TimestampStyle::LongDateTime => "%A, %B %-d, %Y %H:%M",
        TimestampStyle::ShortDateShortTime => "%d/%m/%Y %H:%M",
        TimestampStyle::ShortDateMediumTime => "%d/%m/%Y %H:%M:%S",
    };
    Some(
        time.to_zoned_datetime(zone.clone())
            .strftime(pattern)
            .to_string(),
    )
}

/// "in 5 minutes", "3 days ago": the largest whole unit between the two.
fn relative(time: Timestamp, now: Timestamp) -> String {
    let seconds = time.as_second() - now.as_second();
    let past = seconds < 0;
    let seconds = seconds.unsigned_abs();
    if seconds < 45 {
        return match past {
            true => "a few seconds ago",
            false => "in a few seconds",
        }
        .to_owned();
    }
    const UNITS: [(u64, &str); 6] = [
        (365 * 24 * 3600, "year"),
        (30 * 24 * 3600, "month"),
        (24 * 3600, "day"),
        (3600, "hour"),
        (60, "minute"),
        (1, "second"),
    ];
    let (count, unit) = UNITS
        .iter()
        .map(|&(size, unit)| (seconds / size, unit))
        .find(|&(count, _)| count > 0)
        .unwrap_or((seconds, "second"));
    let plural = if count == 1 { "" } else { "s" };
    match past {
        true => format!("{count} {unit}{plural} ago"),
        false => format!("in {count} {unit}{plural}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tuesday, 4 March 2025, 09:05:07 UTC.
    const TIME: i64 = 1_741_079_107;

    fn at(style: TimestampStyle) -> String {
        format(TIME, style, Timestamp::UNIX_EPOCH, &TimeZone::UTC).expect("in range")
    }

    fn relative_from(now: i64) -> String {
        let now = Timestamp::from_second(now).expect("in range");
        format(TIME, TimestampStyle::Relative, now, &TimeZone::UTC).expect("in range")
    }

    #[test]
    fn formats_each_style_in_the_zone() {
        assert_eq!(at(TimestampStyle::ShortTime), "09:05");
        assert_eq!(at(TimestampStyle::LongTime), "09:05:07");
        assert_eq!(at(TimestampStyle::ShortDate), "04/03/2025");
        assert_eq!(at(TimestampStyle::LongDate), "March 4, 2025");
        assert_eq!(at(TimestampStyle::ShortDateTime), "March 4, 2025 09:05");
        assert_eq!(
            at(TimestampStyle::LongDateTime),
            "Tuesday, March 4, 2025 09:05"
        );
        assert_eq!(at(TimestampStyle::ShortDateShortTime), "04/03/2025 09:05");
        assert_eq!(
            at(TimestampStyle::ShortDateMediumTime),
            "04/03/2025 09:05:07"
        );
    }

    #[test]
    fn relative_time_counts_the_largest_unit() {
        assert_eq!(relative_from(TIME - 10), "in a few seconds");
        assert_eq!(relative_from(TIME + 300), "5 minutes ago");
        assert_eq!(relative_from(TIME - 3600), "in 1 hour");
        assert_eq!(relative_from(TIME + 3 * 86_400 + 5), "3 days ago");
        assert_eq!(relative_from(TIME - 2 * 365 * 86_400), "in 2 years");
    }

    #[test]
    fn a_time_past_the_calendar_has_no_text() {
        let far = 8_000_000_000_000;
        assert_eq!(
            format(
                far,
                TimestampStyle::ShortTime,
                Timestamp::UNIX_EPOCH,
                &TimeZone::UTC
            ),
            None
        );
    }
}
