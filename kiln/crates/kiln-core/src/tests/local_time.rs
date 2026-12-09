// SPDX-License-Identifier: Apache-2.0

//! Civil dates, local time and UTC stamps from `platform::local_time`.

use std::time::{Duration, UNIX_EPOCH};

use crate::platform::local_time::{
    LocalTime, civil_from_days, days_from_civil, local, unix_seconds, utc_rfc3339,
};

/// Set in the child [`local_reads_the_zones_fields`] runs.
const CHILD: &str = "KILN_LOCAL_TIME_TEST_FIELDS";

#[test]
fn civil_from_days_inverts_days_from_civil() {
    let (first, last) = (days_from_civil(1600, 1, 1), days_from_civil(2400, 12, 31));
    let mut expected = (1600, 1, 1);
    for days in first..=last {
        let date = civil_from_days(days);
        assert_eq!(date, expected, "day {days}");
        assert_eq!(days_from_civil(date.0, date.1, date.2), days);
        expected = next_day(date);
    }
    assert_eq!(expected, (2401, 1, 1));

    assert_eq!(civil_from_days(0), (1970, 1, 1));
    assert_eq!(civil_from_days(-1), (1969, 12, 31));
    assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    assert_eq!(civil_from_days(20_795), (2026, 12, 8));
    // 1900 is no leap year.
    assert_eq!(
        civil_from_days(days_from_civil(1900, 2, 28) + 1),
        (1900, 3, 1)
    );
}

/// The day after `date`, counted by the calendar's rules.
fn next_day((year, month, day): (i64, u32, u32)) -> (i64, u32, u32) {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let length = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    match (day < length, month < 12) {
        (true, _) => (year, month, day + 1),
        (false, true) => (year, month + 1, 1),
        (false, false) => (year + 1, 1, 1),
    }
}

/// The zone the C library is given: this test runs itself again in a child
/// process with `TZ` set, as the zone is read once per process.
#[test]
fn local_reads_the_zones_fields() {
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::local_time::local_reads_the_zones_fields",
                "--test-threads=1",
            ])
            .env("TZ", "XST-5:30")
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success(), "TZ=XST-5:30");
        return;
    }
    let at = |year, month, day, hour, minute, second| LocalTime {
        year,
        month,
        day,
        hour,
        minute,
        second,
    };
    assert_eq!(local(0), Some(at(1970, 1, 1, 5, 30, 0)));
    assert_eq!(local(1_796_698_089), Some(at(2026, 12, 8, 8, 18, 9)));
}

#[test]
fn utc_rfc3339_is_to_the_millisecond() {
    let time = UNIX_EPOCH + Duration::from_millis(1_796_698_089_123);
    assert_eq!(utc_rfc3339(time), "2026-12-08T02:48:09.123Z");
    assert_eq!(utc_rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
}

#[test]
fn unix_seconds_floor_before_the_epoch() {
    let at = |millis: i64| {
        let offset = Duration::from_millis(millis.unsigned_abs());
        if millis < 0 {
            UNIX_EPOCH - offset
        } else {
            UNIX_EPOCH + offset
        }
    };
    assert_eq!(unix_seconds(UNIX_EPOCH), 0);
    assert_eq!(unix_seconds(at(1_796_698_089_123)), 1_796_698_089);
    assert_eq!(unix_seconds(at(-1_000)), -1);
    assert_eq!(unix_seconds(at(-100)), -1);
    assert_eq!(unix_seconds(at(-1_100)), -2);
    // A day before the epoch is 1969-12-31 by the calendar.
    assert_eq!(
        civil_from_days(unix_seconds(at(-1_000)).div_euclid(86_400)),
        (1969, 12, 31)
    );
}
