//! RFC 3339 times, compared as instants.

use crate::context::Context;

/// A time the gateway sent. openapi.yaml has times in UTC, so another offset fails the test,
/// which goes on.
pub(crate) fn read(context: &Context<'_>, text: &str) -> Option<Moment> {
    let read = moment(text)?;
    if !in_utc(text) {
        let _ = context.failed("the gateway sent a time that is not in UTC");
    }
    Some(read)
}

fn in_utc(text: &str) -> bool {
    ["Z", "z", "+00:00", "-00:00"]
        .iter()
        .any(|utc| text.ends_with(utc))
}

/// Seconds since 1970 in UTC, and the digits of the fraction with no trailing zero.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Moment {
    seconds: i64,
    fraction: String,
}

/// `None` for anything that is not an RFC 3339 date-time.
pub(crate) fn moment(text: &str) -> Option<Moment> {
    let bytes = text.as_bytes();
    let number = |from: usize, length: usize| -> Option<i64> {
        let digits = bytes.get(from..from + length)?;
        digits.iter().try_fold(0, |sum, b| {
            b.is_ascii_digit().then(|| sum * 10 + i64::from(b - b'0'))
        })
    };
    let is = |at: usize, wanted: &[u8]| bytes.get(at).is_some_and(|b| wanted.contains(b));
    let separated = is(4, b"-") && is(7, b"-") && is(10, b"Tt") && is(13, b":") && is(16, b":");
    let (year, month, day) = (number(0, 4)?, number(5, 2)?, number(8, 2)?);
    let (hour, minute, second) = (number(11, 2)?, number(14, 2)?, number(17, 2)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    // A second of 60 is a leap second.
    if !separated || !(1..=days).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    let mut at = 19;
    let mut fraction = "";
    if is(at, b".") {
        let digits = bytes[at + 1..].iter().take_while(|b| b.is_ascii_digit());
        let end = at + 1 + digits.count();
        if end == at + 1 {
            return None;
        }
        fraction = text.get(at + 1..end)?;
        at = end;
    }
    let offset = if is(at, b"Zz") && bytes.len() == at + 1 {
        0
    } else if is(at, b"+-") && is(at + 3, b":") && bytes.len() == at + 6 {
        let (hours, minutes) = (number(at + 1, 2)?, number(at + 4, 2)?);
        if hours > 23 || minutes > 59 {
            return None;
        }
        let sign = if is(at, b"-") { -1 } else { 1 };
        sign * (hours * 3600 + minutes * 60)
    } else {
        return None;
    };

    let local = days_from_1970(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    Some(Moment {
        seconds: local - offset,
        fraction: fraction.trim_end_matches('0').to_owned(),
    })
}

/// Howard Hinnant's `days_from_civil`, for the proleptic Gregorian calendar.
fn days_from_1970(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let month = (month + 9) % 12;
    let of_year = (153 * month + 2) / 5 + day - 1;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_instant_written_many_ways_is_equal() {
        let plain = moment("2031-06-01T00:00:00Z").unwrap();
        for same in [
            "2031-06-01t00:00:00z",
            "2031-06-01T00:00:00.000Z",
            "2031-06-01T00:00:00+00:00",
            "2031-06-01T00:00:00-00:00",
            "2031-06-01T02:30:00+02:30",
            "2031-05-31T19:00:00-05:00",
        ] {
            assert_eq!(moment(same).as_ref(), Some(&plain), "{same}");
        }
        for other in [
            "2031-06-01T00:00:00.001Z",
            "2031-06-01T00:00:00.000000000001Z",
            "2031-06-01T00:00:01Z",
            "2031-06-01T00:00:00+00:01",
            "2030-06-01T00:00:00Z",
        ] {
            assert_ne!(moment(other).unwrap(), plain, "{other}");
        }
        assert_eq!(moment("1970-01-01T00:00:00Z").unwrap().seconds, 0);
        let leap_day = moment("2000-02-29T12:00:00Z").unwrap();
        assert_eq!(leap_day.seconds, 951_825_600);
    }

    #[test]
    fn refuses_what_is_not_a_date_time() {
        for bad in [
            "",
            "tomorrow",
            "2031-06-01",
            "2031-06-01T00:00:00",
            "2031-06-01 00:00:00Z",
            "2031-6-01T00:00:00Z",
            "2031-13-01T00:00:00Z",
            "2031-02-29T00:00:00Z",
            "2100-02-29T00:00:00Z",
            "2031-04-31T00:00:00Z",
            "2031-06-00T00:00:00Z",
            "2031-06-01T24:00:00Z",
            "2031-06-01T00:60:00Z",
            "2031-06-01T00:00:61Z",
            "2031-06-01T00:00:00.Z",
            "2031-06-01T00:00:00+0000",
            "2031-06-01T00:00:00+24:00",
            "2031-06-01T00:00:00+00:60",
            "2031-06-01T00:00:00Zjunk",
            "2031-06-01T00:00:00+00:00 ",
            "２０３１-06-01T00:00:00Z",
        ] {
            assert_eq!(moment(bad), None, "{bad}");
        }
    }
}
