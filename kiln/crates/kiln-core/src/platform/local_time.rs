// SPDX-License-Identifier: Apache-2.0

//! Civil dates and the user's local time. [`civil_from_days`] and
//! [`days_from_civil`] convert between days since 1970-01-01 and proleptic
//! Gregorian dates; [`unix_seconds`] counts a moment's seconds from the
//! epoch and [`utc_rfc3339`] stamps it in UTC. [`local`] is the
//! date and time of day the user's clock read at a moment, and
//! [`utc_offset`] the local time zone's offset from UTC then, for text that
//! shows a time as the user saw it (Vim's `:undolist`). The system's zone
//! rules decide both, daylight saving included, and the `TZ` environment
//! variable where the platform's C library reads one.

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds east of UTC that local time was at `unix_ms` (milliseconds since
/// the Unix epoch): 19800 in India, -18000 in New York's winter. 0 where
/// the platform can't tell.
pub fn utc_offset(unix_ms: u64) -> i32 {
    let seconds = i64::try_from(unix_ms / 1000).unwrap_or(i64::MAX);
    local(seconds).map_or(0, |local| local.offset_from(seconds))
}

/// A moment's local date and time of day, as the C library's `tm` has
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i64,
    /// 1 to 12.
    pub month: u32,
    /// 1 to 31.
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    /// 0 to 59: a leap second reads as the second before it.
    pub second: u32,
}

impl LocalTime {
    /// How far these local fields are ahead of `utc` (seconds since the
    /// Unix epoch), the moment they show.
    fn offset_from(&self, utc: i64) -> i32 {
        let local = days_from_civil(self.year, self.month, self.day) * 86_400
            + i64::from(self.hour) * 3600
            + i64::from(self.minute) * 60
            + i64::from(self.second);
        let offset = local.saturating_sub(utc);
        i32::try_from(offset).unwrap_or(0)
    }
}

/// The days from 1970-01-01 to the proleptic Gregorian date given, `month`
/// 1 to 12 (Howard Hinnant's `days_from_civil`).
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let (month, day) = (i64::from(month), i64::from(day));
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let shifted = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * shifted + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The proleptic Gregorian date `days` after 1970-01-01: year, month 1 to
/// 12, day (Howard Hinnant's `civil_from_days`).
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    // Both in range by construction: 1 to 31 and 1 to 12.
    let day = (of_year - (153 * shifted + 2) / 5 + 1) as u32;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// `time` in whole seconds since the Unix epoch, negative before it and
/// floored as the C library's `time` is: a tenth of a second before the
/// epoch is -1. Saturates at the ends of `i64`.
pub fn unix_seconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        Err(before) => {
            let before = before.duration();
            let whole = i64::try_from(before.as_secs()).unwrap_or(i64::MAX);
            let part = i64::from(before.subsec_nanos() > 0);
            0i64.saturating_sub(whole).saturating_sub(part)
        }
    }
}

/// `time` as RFC 3339 in UTC, to the millisecond:
/// `2026-12-04T10:15:02.123Z`. A time before the epoch reads as the epoch.
pub fn utc_rfc3339(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = since.as_secs();
    let (days, of_day) = (secs / 86_400, secs % 86_400);
    let (year, month, day) = civil_from_days(i64::try_from(days).unwrap_or(i64::MAX));
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        of_day / 3600,
        of_day / 60 % 60,
        of_day % 60,
        since.subsec_millis()
    )
}

#[cfg(any(unix, windows))]
impl From<&libc::tm> for LocalTime {
    fn from(tm: &libc::tm) -> Self {
        let field = |value: libc::c_int| u32::try_from(value).unwrap_or(0);
        Self {
            year: i64::from(tm.tm_year) + 1900,
            month: field(tm.tm_mon) + 1,
            day: field(tm.tm_mday),
            hour: field(tm.tm_hour),
            minute: field(tm.tm_min),
            // A leap second reads as the second before it.
            second: field(tm.tm_sec.min(59)),
        }
    }
}

/// The local date and time of day at `unix_secs` (seconds since the Unix
/// epoch), as the C library's zone rules give it. `None` where the platform
/// has no C library to ask, or the call fails.
#[cfg(unix)]
pub fn local(unix_secs: i64) -> Option<LocalTime> {
    // `time_t`, unnamed: musl's libc deprecates the alias.
    #[allow(
        clippy::useless_conversion,
        reason = "time_t is 32 bits on some targets"
    )]
    let seconds = unix_secs.try_into().ok()?;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: `seconds` and `tm` are valid for the call.
    if unsafe { libc::localtime_r(&seconds, tm.as_mut_ptr()) }.is_null() {
        return None;
    }
    // SAFETY: `localtime_r` succeeded, so it filled `tm`.
    let tm = unsafe { tm.assume_init() };
    Some(LocalTime::from(&tm))
}

/// The local date and time of day at `unix_secs` (seconds since the Unix
/// epoch), from the C runtime's `localtime_s`, Windows' `localtime_r`.
/// `None` when the call fails.
#[cfg(windows)]
pub fn local(unix_secs: i64) -> Option<LocalTime> {
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    unsafe extern "C" {
        #[link_name = "_localtime64_s"]
        fn localtime_s(tm: *mut libc::tm, time: *const i64) -> libc::c_int;
    }
    // SAFETY: `unix_secs` and `tm` are valid for the call.
    if unsafe { localtime_s(tm.as_mut_ptr(), &unix_secs) } != 0 {
        return None;
    }
    // SAFETY: `localtime_s` succeeded, so it filled `tm`.
    let tm = unsafe { tm.assume_init() };
    Some(LocalTime::from(&tm))
}

/// No C library's zone rules to ask.
#[cfg(not(any(unix, windows)))]
pub fn local(_unix_secs: i64) -> Option<LocalTime> {
    None
}

#[cfg(test)]
mod tests {
    use super::{LocalTime, days_from_civil, utc_offset};

    /// Set in the child [`the_offset_is_the_time_zones`] runs.
    const CHILD: &str = "KILN_LOCAL_TIME_TEST_ZONE";

    #[test]
    fn days_count_from_the_epoch() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(1969, 12, 31), -1);
        assert_eq!(days_from_civil(2000, 2, 29), 11_016);
        assert_eq!(days_from_civil(2026, 12, 8), 20_795);
    }

    #[test]
    fn fields_ahead_of_utc_are_east() {
        // 2026-12-08 02:48:09 UTC.
        let utc = 1_796_698_089;
        let fields = |day, hour, minute| LocalTime {
            year: 2026,
            month: 12,
            day,
            hour,
            minute,
            second: 9,
        };
        assert_eq!(fields(8, 2, 48).offset_from(utc), 0);
        assert_eq!(fields(8, 8, 18).offset_from(utc), 19_800);
        assert_eq!(fields(7, 21, 48).offset_from(utc), -18_000);
    }

    /// The zone the C library is given: this test runs itself again in a
    /// child process with `TZ` set, as the zone is read once per process.
    #[test]
    fn the_offset_is_the_time_zones() {
        let Some(zone) = std::env::var_os(CHILD) else {
            // POSIX zones, no daylight saving: 5:30 east, then 3 west.
            for (zone, offset) in [("XST-5:30", "19800"), ("YST3", "-10800"), ("UTC0", "0")] {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "platform::local_time::tests::the_offset_is_the_time_zones",
                        "--test-threads=1",
                    ])
                    .env("TZ", zone)
                    .env(CHILD, offset)
                    .status()
                    .unwrap();
                assert!(status.success(), "TZ={zone}");
            }
            return;
        };
        let expected: i32 = zone.to_str().unwrap().parse().unwrap();
        for unix_ms in [0, 1_796_698_089_000, 4_102_444_800_000] {
            assert_eq!(utc_offset(unix_ms), expected, "at {unix_ms}");
        }
    }
}
