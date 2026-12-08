// SPDX-License-Identifier: Apache-2.0

//! The local time zone's offset from UTC at a moment, for text that shows a
//! time as the user's clock read it then (Vim's `:undolist`). The system's
//! zone rules decide it, daylight saving included, and the `TZ`
//! environment variable where the platform's C library reads one.

/// Seconds east of UTC that local time was at `unix_ms` (milliseconds since
/// the Unix epoch): 19800 in India, -18000 in New York's winter. 0 where
/// the platform can't tell.
pub fn utc_offset(unix_ms: u64) -> i32 {
    let seconds = i64::try_from(unix_ms / 1000).unwrap_or(i64::MAX);
    local_fields(seconds).map_or(0, |local| local.offset_from(seconds))
}

/// A moment's local date and time of day, as the C library's `tm` has
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LocalFields {
    year: i64,
    /// 1 to 12.
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
}

impl LocalFields {
    /// How far these local fields are ahead of `utc` (seconds since the
    /// Unix epoch), the moment they show.
    fn offset_from(&self, utc: i64) -> i32 {
        let local = days_from_civil(self.year, self.month, self.day) * 86_400
            + self.hour * 3600
            + self.minute * 60
            + self.second;
        let offset = local.saturating_sub(utc);
        i32::try_from(offset).unwrap_or(0)
    }
}

/// The days from 1970-01-01 to the proleptic Gregorian date given (Howard
/// Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let shifted = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * shifted + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(any(unix, windows))]
impl From<&libc::tm> for LocalFields {
    fn from(tm: &libc::tm) -> Self {
        Self {
            year: i64::from(tm.tm_year) + 1900,
            month: i64::from(tm.tm_mon) + 1,
            day: i64::from(tm.tm_mday),
            hour: i64::from(tm.tm_hour),
            minute: i64::from(tm.tm_min),
            // A leap second reads as the second before it.
            second: i64::from(tm.tm_sec.min(59)),
        }
    }
}

#[cfg(unix)]
fn local_fields(seconds: i64) -> Option<LocalFields> {
    let seconds = libc::time_t::try_from(seconds).ok()?;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: `seconds` and `tm` are valid for the call.
    if unsafe { libc::localtime_r(&seconds, tm.as_mut_ptr()) }.is_null() {
        return None;
    }
    // SAFETY: `localtime_r` succeeded, so it filled `tm`.
    let tm = unsafe { tm.assume_init() };
    Some(LocalFields::from(&tm))
}

/// The C runtime's `localtime_s`, Windows' `localtime_r`.
#[cfg(windows)]
fn local_fields(seconds: i64) -> Option<LocalFields> {
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    unsafe extern "C" {
        #[link_name = "_localtime64_s"]
        fn localtime_s(tm: *mut libc::tm, time: *const i64) -> libc::c_int;
    }
    // SAFETY: `seconds` and `tm` are valid for the call.
    if unsafe { localtime_s(tm.as_mut_ptr(), &seconds) } != 0 {
        return None;
    }
    // SAFETY: `localtime_s` succeeded, so it filled `tm`.
    let tm = unsafe { tm.assume_init() };
    Some(LocalFields::from(&tm))
}

/// No C library's zone rules to ask.
#[cfg(not(any(unix, windows)))]
fn local_fields(_seconds: i64) -> Option<LocalFields> {
    None
}

#[cfg(test)]
mod tests {
    use super::{LocalFields, days_from_civil, utc_offset};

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
        let fields = |day, hour, minute| LocalFields {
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
                        "local_time::tests::the_offset_is_the_time_zones",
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
