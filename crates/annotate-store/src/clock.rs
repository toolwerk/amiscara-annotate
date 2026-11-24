//! Wall clock and the calendar dates the store needs: the month of a log file and the day
//! of a device entry, both in UTC.

use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds in one day.
pub const DAY_MS: u64 = 86_400_000;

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

/// The day of a date `yyyy-mm-dd` as [`date_of`] writes it, counted in days since
/// 1970-01-01; `None` for any other text or a day that does not exist. The day of `ms` is
/// `ms / DAY_MS`, so two dates are compared in whole days (#36).
#[must_use]
pub fn days_of(date: &str) -> Option<u64> {
    let mut parts = date.splitn(3, '-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    let digits = |text: &str, len: usize| {
        text.len() == len && text.bytes().all(|byte| byte.is_ascii_digit())
    };
    if !digits(year, 4) || !digits(month, 2) || !digits(day, 2) {
        return None;
    }
    let (year, month, day): (u64, u64, u64) =
        (year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days counted from 0000-03-01, as in `civil`.
    let year_of_march = if month <= 2 { year - 1 } else { year };
    let era = year_of_march / 400;
    let year_of_era = year_of_march - era * 400;
    let month_index = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = (era * 146_097 + day_of_era).checked_sub(719_468)?;
    // A day past the end of its month (2026-02-30) would name another day.
    (civil(days) == (year, month, day)).then_some(days)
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
    fn days_of_dates() {
        assert_eq!(days_of("1970-01-01"), Some(0));
        assert_eq!(
            days_of(&date_of(1_795_183_625_000)),
            Some(1_795_183_625_000 / DAY_MS)
        );
        assert_eq!(days_of("2000-02-29"), Some(951_782_400_000 / DAY_MS));
        assert_eq!(days_of("2100-03-01"), Some(4_107_542_400_000 / DAY_MS));
        for wrong in [
            "",
            "2026-11",
            "2026-11-1",
            "2026-1-01",
            "02026-11-01",
            "2026-13-01",
            "2026-00-01",
            "2026-02-30",
            "2100-02-29",
            "1969-12-31",
            "2026-11-01T00",
            "2026/11/01",
            "x026-11-01",
        ] {
            assert_eq!(days_of(wrong), None, "{wrong}");
        }
        // Every day from 1970 to 2400 is read back as it is written.
        for days in (0..157_000).step_by(7) {
            assert_eq!(days_of(&date_of(days * DAY_MS)), Some(days));
        }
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
