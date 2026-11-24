//! Wall clock and the calendar dates the store needs: the month of a log file and the day
//! of a device entry, both in UTC.

use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds in one day.
const DAY_MS: u64 = 86_400_000;

/// Source of the current time, so tests can set it.
pub trait WallClock: Send + Sync {
    /// Milliseconds since 1970-01-01 UTC.
    fn now_ms(&self) -> u64;
}

/// The clock of the system. A time before 1970 counts as `0`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl WallClock for SystemClock {
    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            })
    }
}

/// Year, month (1 to 12) and day (1 to 31) of the day `days` after 1970-01-01, proleptic
/// Gregorian calendar.
fn civil(days: u64) -> (u64, u64, u64) {
    // Days counted from 0000-03-01, so the leap day is the last day of a year.
    let z = days + 719_468;
    let era = z / 146_097;
    let day_of_era = z % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

/// Year and month of `ms` in UTC.
pub(crate) fn month_parts(ms: u64) -> (u64, u64) {
    let (year, month, _) = civil(ms / DAY_MS);
    (year, month)
}

/// A month as `yyyy-mm`.
pub(crate) fn month_name((year, month): (u64, u64)) -> String {
    format!("{year:04}-{month:02}")
}

/// The month of `ms` in UTC as `yyyy-mm`, the name of a log file without `.jsonl`.
#[must_use]
pub fn month_of(ms: u64) -> String {
    month_name(month_parts(ms))
}

/// The day of `ms` in UTC as `yyyy-mm-dd`, as a device entry carries it.
#[must_use]
pub fn date_of(ms: u64) -> String {
    let (year, month, day) = civil(ms / DAY_MS);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The time of `ms` in UTC as `yyyy-mm-ddThh:mm:ssZ`, whole seconds, as annotations carry
/// it in `created` and `modified` (data concept, 5.1).
#[must_use]
pub fn time_of(ms: u64) -> String {
    let (year, month, day) = civil(ms / DAY_MS);
    let seconds = (ms % DAY_MS) / 1000;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_in_utc() {
        assert_eq!(date_of(0), "1970-01-01");
        assert_eq!(month_of(0), "1970-01");
        // 2026-11-20T14:07:05Z
        assert_eq!(date_of(1_795_183_625_000), "2026-11-20");
        // Last and first millisecond of a month.
        assert_eq!(month_of(1_798_761_599_999), "2026-12");
        assert_eq!(month_of(1_798_761_600_000), "2027-01");
        // Leap day and the day after.
        assert_eq!(date_of(951_782_400_000), "2000-02-29");
        assert_eq!(date_of(951_868_800_000), "2000-03-01");
        assert_eq!(date_of(4_107_456_000_000), "2100-02-28");
        assert_eq!(date_of(4_107_542_400_000), "2100-03-01");
    }

    #[test]
    fn times_in_utc() {
        assert_eq!(time_of(0), "1970-01-01T00:00:00Z");
        assert_eq!(time_of(1_795_183_625_999), "2026-11-20T14:07:05Z");
        assert_eq!(time_of(1_798_761_599_999), "2026-12-31T23:59:59Z");
    }

    #[test]
    fn every_day_follows_the_one_before() {
        // Walks 1970 to 2400 day by day: the day goes up by one or starts a new month.
        let mut last = civil(0);
        for days in 1..157_000 {
            let next = civil(days);
            let (year, month, day) = last;
            let fine = next == (year, month, day + 1)
                || (next.2 == 1 && (next == (year, month + 1, 1) || next == (year + 1, 1, 1)));
            assert!(fine, "{last:?} -> {next:?}");
            last = next;
        }
        assert_eq!(last.0, 2399);
    }

    #[test]
    fn the_largest_clock_time_has_a_month() {
        assert_eq!(month_of(annotate_model::MAX_HLC_MILLIS).len(), 9);
    }

    #[test]
    fn system_clock_is_after_2025() {
        assert!(SystemClock.now_ms() > 1_735_689_600_000);
    }
}
