//! Time parsing and formatting utilities for CEL timestamps and durations.
//!
//! This module provides functions to parse and format timestamps and durations
//! according to CEL specification requirements. Calendar fields are computed
//! here; only the time zone database comes from `jiff`, or, in a build
//! without it, from the host `set_zone_offsets` names.

use std::sync::OnceLock;

use super::value::{Duration, Timestamp};

/// A host's time zones: the offset, in seconds east of UTC, of the zone
/// with a name at an instant in Unix seconds, or `None` for a name that is
/// not a zone.
pub type ZoneOffsets = fn(&str, i64) -> Option<i32>;

static ZONE_OFFSETS: OnceLock<ZoneOffsets> = OnceLock::new();

/// Takes a named zone's offsets from `offsets` when the time zone database
/// does not know the name: in a build without it, every zone's. The first
/// call wins.
pub fn set_zone_offsets(offsets: ZoneOffsets) {
    let _ = ZONE_OFFSETS.set(offsets);
}

/// Parse an RFC 3339 timestamp string.
///
/// Supports formats like:
/// - "2009-02-13T23:31:30Z"
/// - "2009-02-13T23:31:30.123456789Z"
/// - "2009-02-13T23:31:30+01:00"
pub fn parse_timestamp(s: &str) -> Result<Timestamp, String> {
    let ts = parse_rfc3339(s).ok_or_else(|| format!("invalid timestamp format: {s:?}"))?;

    if !ts.is_valid() {
        return Err("timestamp out of range: must be between year 0001 and 9999".to_string());
    }

    Ok(ts)
}

/// RFC 3339's `date-time`: `YYYY-MM-DDTHH:MM:SS[.fraction](Z|+HH:MM|-HH:MM)`,
/// with `t` and `z` accepted in lower case, a fraction of 1 to 9 digits, and
/// every field in its range.
fn parse_rfc3339(s: &str) -> Option<Timestamp> {
    let b = s.as_bytes();
    let digits = |from: usize, len: usize| -> Option<i64> {
        let part = b.get(from..from + len)?;
        part.iter().try_fold(0i64, |acc, &c| {
            c.is_ascii_digit().then(|| acc * 10 + i64::from(c - b'0'))
        })
    };
    let at = |i: usize, want: &[u8]| b.get(i).is_some_and(|c| want.contains(c));
    if !(at(4, b"-") && at(7, b"-") && at(10, b"Tt") && at(13, b":") && at(16, b":")) {
        return None;
    }
    let (year, month, day) = (digits(0, 4)?, digits(5, 2)?, digits(8, 2)?);
    let (hour, minute, second) = (digits(11, 2)?, digits(14, 2)?, digits(17, 2)?);
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let mut i = 19;
    let mut nanos = 0i64;
    if at(i, b".") {
        let start = i + 1;
        let len = b[start..].iter().take_while(|c| c.is_ascii_digit()).count();
        if len == 0 || len > 9 {
            return None;
        }
        nanos = digits(start, len)? * 10i64.pow(9 - len as u32);
        i = start + len;
    }
    let offset = match b.get(i..)? {
        b"Z" | b"z" => 0,
        [sign @ (b'+' | b'-'), _, _, b':', _, _] => {
            let (h, m) = (digits(i + 1, 2)?, digits(i + 4, 2)?);
            if h > 23 || m > 59 {
                return None;
            }
            let total = h * 3600 + m * 60;
            if *sign == b'-' {
                -total
            } else {
                total
            }
        }
        _ => return None,
    };
    let seconds =
        days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - offset;
    Some(Timestamp::new(seconds, nanos as i32))
}

/// Parse a CEL duration string.
///
/// Supports formats like:
/// - "100s" - 100 seconds
/// - "1.5h" - 1.5 hours
/// - "30m" - 30 minutes
/// - "1h30m" - 1 hour 30 minutes
/// - "1h30m45s" - 1 hour 30 minutes 45 seconds
/// - "100ms" - 100 milliseconds
/// - "100us" - 100 microseconds
/// - "100ns" - 100 nanoseconds
/// - "-30s" - negative 30 seconds
pub fn parse_duration(s: &str) -> Result<Duration, String> {
    if s.is_empty() {
        return Err("empty duration string".to_string());
    }

    let (negative, s) = if let Some(rest) = s.strip_prefix('-') {
        (true, rest)
    } else {
        (false, s)
    };

    if s.is_empty() {
        return Err("invalid duration: no value".to_string());
    }

    let mut total_nanos: i128 = 0;
    let mut remaining = s;

    while !remaining.is_empty() {
        // Parse the numeric part (including optional decimal point)
        let num_end = remaining
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(remaining.len());

        if num_end == 0 {
            return Err(format!(
                "invalid duration format: expected number at '{}'",
                remaining
            ));
        }

        let num_str = &remaining[..num_end];
        remaining = &remaining[num_end..];

        // Parse the unit
        let unit_end = remaining
            .find(|c: char| c.is_ascii_digit() || c == '.')
            .unwrap_or(remaining.len());

        if unit_end == 0 {
            return Err(format!(
                "invalid duration: missing unit after '{}'",
                num_str
            ));
        }

        let unit = &remaining[..unit_end];
        remaining = &remaining[unit_end..];

        // Convert to nanoseconds based on unit
        let multiplier: i128 = match unit {
            "h" => 3_600_000_000_000,    // hours
            "m" => 60_000_000_000,       // minutes
            "s" => 1_000_000_000,        // seconds
            "ms" => 1_000_000,           // milliseconds
            "us" | "\u{00b5}s" => 1_000, // microseconds (supports μs)
            "ns" => 1,                   // nanoseconds
            _ => return Err(format!("invalid duration unit: '{}'", unit)),
        };

        // Parse the number (may be floating point)
        if num_str.contains('.') {
            let num: f64 = num_str
                .parse()
                .map_err(|_| format!("invalid number in duration: '{}'", num_str))?;
            total_nanos += (num * multiplier as f64) as i128;
        } else {
            let num: i128 = num_str
                .parse()
                .map_err(|_| format!("invalid number in duration: '{}'", num_str))?;
            total_nanos += num * multiplier;
        }
    }

    if negative {
        total_nanos = -total_nanos;
    }

    // Convert to seconds and nanos
    let seconds = (total_nanos / 1_000_000_000) as i64;
    let nanos = (total_nanos % 1_000_000_000) as i32;

    let duration = Duration::new(seconds, nanos);

    if !duration.is_valid() {
        return Err("duration out of range: must be within approximately 10000 years".to_string());
    }

    Ok(duration)
}

/// Format a timestamp as an RFC 3339 string with nanosecond precision.
///
/// Examples:
/// - "2009-02-13T23:31:30Z" (no fractional seconds)
/// - "2009-02-13T23:31:30.123456789Z" (with nanoseconds)
pub fn format_timestamp(ts: &Timestamp) -> String {
    let Some(dt) = ts.to_datetime_utc() else {
        // Fallback for invalid timestamps
        return format!("{}s", ts.seconds);
    };
    let mut out = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second
    );
    if ts.nanos != 0 {
        // Format with nanoseconds, trimming trailing zeros
        let nanos_str = format!("{:09}", ts.nanos);
        out.push('.');
        out.push_str(nanos_str.trim_end_matches('0'));
    }
    out.push('Z');
    out
}

/// Format a duration as a string.
///
/// CEL format: "Xs" or "X.XXXXXXXXXs" for durations with fractional seconds.
pub fn format_duration(d: &Duration) -> String {
    if d.nanos == 0 {
        format!("{}s", d.seconds)
    } else {
        // Format with fractional seconds
        let total_nanos = d.seconds as i128 * 1_000_000_000 + d.nanos as i128;
        let sign = if total_nanos < 0 { "-" } else { "" };
        let abs_nanos = total_nanos.abs();
        let secs = abs_nanos / 1_000_000_000;
        let frac = abs_nanos % 1_000_000_000;

        if frac == 0 {
            format!("{}{}s", sign, secs)
        } else {
            // Format fractional part, trimming trailing zeros
            let frac_str = format!("{:09}", frac);
            let trimmed = frac_str.trim_end_matches('0');
            format!("{}{}.{}s", sign, secs, trimmed)
        }
    }
}

/// Parse a timezone string.
///
/// Supports:
/// - IANA timezone names: "America/New_York", "Europe/London", "Australia/Sydney"
/// - Fixed UTC offsets: "+01:00", "-05:30", "02:00" (positive assumed)
pub fn parse_timezone(tz: &str) -> Result<TimezoneInfo, String> {
    // First, try parsing as an IANA timezone name
    if let Ok(zone) = jiff::tz::TimeZone::get(tz) {
        return Ok(TimezoneInfo::Iana(zone));
    }

    // Try parsing as a fixed offset, then as a zone the host knows
    let fixed = parse_fixed_offset(tz);
    if fixed.is_err() {
        if let Some(&offsets) = ZONE_OFFSETS.get() {
            if offsets(tz, 0).is_some() {
                return Ok(TimezoneInfo::Host(tz.to_string(), offsets));
            }
        }
    }
    fixed.map(TimezoneInfo::Fixed)
}

/// Parse a fixed UTC offset string like "+01:00", "-05:30", or "02:00", in
/// seconds east of UTC.
fn parse_fixed_offset(s: &str) -> Result<i32, String> {
    let s = s.trim();

    if s.is_empty() {
        return Err("empty timezone string".to_string());
    }

    // Determine sign and remaining string
    let (negative, rest) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (false, r)
    } else {
        // No sign prefix - assume positive
        (false, s)
    };

    // Parse hours and minutes
    let parts: Vec<&str> = rest.split(':').collect();
    if parts.len() != 2 {
        return Err(format!("invalid timezone offset format: '{}'", s));
    }

    let hours: i32 = parts[0]
        .parse()
        .map_err(|_| format!("invalid hours in timezone: '{}'", parts[0]))?;
    let minutes: i32 = parts[1]
        .parse()
        .map_err(|_| format!("invalid minutes in timezone: '{}'", parts[1]))?;

    let total_seconds = hours
        .checked_mul(3600)
        .and_then(|h| h.checked_add(minutes.checked_mul(60)?))
        .filter(|t| t.abs() < 86_400)
        .ok_or_else(|| format!("timezone offset out of range: '{}'", s))?;

    Ok(if negative {
        -total_seconds
    } else {
        total_seconds
    })
}

/// Represents either an IANA timezone or a fixed offset.
pub enum TimezoneInfo {
    /// A zone of the time zone database.
    Iana(jiff::tz::TimeZone),
    /// A fixed offset, in seconds east of UTC.
    Fixed(i32),
    /// A zone of the host's, by its name.
    Host(String, ZoneOffsets),
}

impl TimezoneInfo {
    /// The calendar fields of a timestamp in this timezone.
    pub fn datetime_from_timestamp(&self, ts: &Timestamp) -> Option<CivilDateTime> {
        let offset = match self {
            TimezoneInfo::Iana(zone) => {
                let t = jiff::Timestamp::new(ts.seconds, ts.nanos).ok()?;
                zone.to_offset(t).seconds()
            }
            TimezoneInfo::Fixed(offset) => *offset,
            TimezoneInfo::Host(name, offsets) => offsets(name, ts.seconds)?,
        };
        CivilDateTime::from_unix(ts.seconds.checked_add(i64::from(offset))?, ts.nanos)
    }
}

/// The calendar fields of an instant, in the proleptic Gregorian calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CivilDateTime {
    /// The year, such as 2009.
    pub year: i64,
    /// The month, 1 to 12.
    pub month: i64,
    /// The day of the month, 1 to 31.
    pub day: i64,
    /// Days since the 1st of January, 0 to 365.
    pub ordinal0: i64,
    /// The day of the week, 0 for Sunday to 6 for Saturday.
    pub weekday: i64,
    /// Hours, 0 to 23.
    pub hour: i64,
    /// Minutes, 0 to 59.
    pub minute: i64,
    /// Seconds, 0 to 59.
    pub second: i64,
    /// Nanoseconds, 0 to 999,999,999.
    pub nanosecond: i64,
}

impl CivilDateTime {
    /// The fields of `seconds` and `nanos` since the Unix epoch, read as a
    /// local time.
    pub fn from_unix(seconds: i64, nanos: i32) -> Option<CivilDateTime> {
        if !(0..1_000_000_000).contains(&nanos) {
            return None;
        }
        let days = seconds.div_euclid(86_400);
        let secs = seconds.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        Some(CivilDateTime {
            year,
            month,
            day,
            ordinal0: days - days_from_civil(year, 1, 1),
            // The 1st of January 1970 was a Thursday.
            weekday: (days + 4).rem_euclid(7),
            hour: secs / 3600,
            minute: secs / 60 % 60,
            second: secs % 60,
            nanosecond: i64::from(nanos),
        })
    }
}

fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since the Unix epoch of a date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date of a day since the Unix epoch (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Timestamp accessor component.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimestampComponent {
    /// Full 4-digit year.
    FullYear,
    /// Month (0-11, 0 = January).
    Month,
    /// Day of month (1-31, 1-indexed).
    Date,
    /// Day of month (0-30, 0-indexed).
    DayOfMonth,
    /// Day of week (0-6, 0 = Sunday).
    DayOfWeek,
    /// Day of year (0-365).
    DayOfYear,
    /// Hours (0-23).
    Hours,
    /// Minutes (0-59).
    Minutes,
    /// Seconds (0-59).
    Seconds,
    /// Milliseconds (0-999).
    Milliseconds,
}

impl TimestampComponent {
    /// Get the component value from a timestamp's calendar fields.
    pub fn extract(&self, dt: &CivilDateTime) -> i64 {
        match self {
            TimestampComponent::FullYear => dt.year,
            TimestampComponent::Month => dt.month - 1, // 0-11
            TimestampComponent::Date => dt.day,        // 1-31
            TimestampComponent::DayOfMonth => dt.day - 1, // 0-30
            TimestampComponent::DayOfWeek => dt.weekday, // Sun=0, Sat=6
            TimestampComponent::DayOfYear => dt.ordinal0, // 0-365
            TimestampComponent::Hours => dt.hour,
            TimestampComponent::Minutes => dt.minute,
            TimestampComponent::Seconds => dt.second,
            TimestampComponent::Milliseconds => dt.nanosecond / 1_000_000,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_timestamp_basic() {
        let ts = parse_timestamp("2009-02-13T23:31:30Z").unwrap();
        assert_eq!(ts.seconds, 1234567890);
        assert_eq!(ts.nanos, 0);
    }

    #[test]
    fn test_parse_timestamp_with_nanos() {
        let ts = parse_timestamp("2009-02-13T23:31:30.123456789Z").unwrap();
        assert_eq!(ts.seconds, 1234567890);
        assert_eq!(ts.nanos, 123456789);
    }

    #[test]
    fn test_parse_timestamp_with_offset() {
        let ts = parse_timestamp("2009-02-13T18:31:30-05:00").unwrap();
        assert_eq!(ts.seconds, 1234567890);
    }

    #[test]
    fn test_parse_duration_seconds() {
        let d = parse_duration("100s").unwrap();
        assert_eq!(d.seconds, 100);
        assert_eq!(d.nanos, 0);
    }

    #[test]
    fn test_parse_duration_hours() {
        let d = parse_duration("2h").unwrap();
        assert_eq!(d.seconds, 7200);
    }

    #[test]
    fn test_parse_duration_compound() {
        let d = parse_duration("1h30m").unwrap();
        assert_eq!(d.seconds, 5400);
    }

    #[test]
    fn test_parse_duration_negative() {
        let d = parse_duration("-30s").unwrap();
        assert_eq!(d.seconds, -30);
    }

    #[test]
    fn test_parse_duration_milliseconds() {
        let d = parse_duration("500ms").unwrap();
        assert_eq!(d.seconds, 0);
        assert_eq!(d.nanos, 500_000_000);
    }

    #[test]
    fn test_parse_duration_fractional() {
        let d = parse_duration("1.5h").unwrap();
        assert_eq!(d.seconds, 5400);
    }

    #[test]
    fn test_format_timestamp() {
        let ts = Timestamp::new(1234567890, 0);
        assert_eq!(format_timestamp(&ts), "2009-02-13T23:31:30Z");
    }

    #[test]
    fn test_format_timestamp_with_nanos() {
        let ts = Timestamp::new(1234567890, 123000000);
        assert_eq!(format_timestamp(&ts), "2009-02-13T23:31:30.123Z");
    }

    #[test]
    fn test_format_duration() {
        let d = Duration::new(100, 0);
        assert_eq!(format_duration(&d), "100s");
    }

    #[test]
    fn test_format_duration_with_nanos() {
        let d = Duration::new(1, 500000000);
        assert_eq!(format_duration(&d), "1.5s");
    }

    #[cfg(feature = "tzdb")]
    #[test]
    fn test_parse_timezone_iana() {
        let tz = parse_timezone("America/New_York").unwrap();
        assert!(matches!(tz, TimezoneInfo::Iana(_)));
        // 2009-02-13T23:31:30Z is 18:31:30 in New York (EST, UTC-5).
        let dt = tz
            .datetime_from_timestamp(&Timestamp::new(1234567890, 0))
            .unwrap();
        assert_eq!((dt.day, dt.hour), (13, 18));
    }

    #[test]
    fn test_parse_timezone_from_the_host() {
        // Mars/Olympus, two hours east of UTC before the instant 100, then
        // three; known only to this host.
        set_zone_offsets(|name, seconds| {
            (name == "Mars/Olympus").then_some(if seconds < 100 { 7200 } else { 10800 })
        });
        let tz = parse_timezone("Mars/Olympus").unwrap();
        assert!(matches!(tz, TimezoneInfo::Host(..)));
        let hour = |seconds| {
            tz.datetime_from_timestamp(&Timestamp::new(seconds, 0))
                .unwrap()
                .hour
        };
        assert_eq!((hour(99), hour(100)), (2, 3));
        // An offset is still an offset, and a name no one knows an error.
        assert!(matches!(
            parse_timezone("+05:30").unwrap(),
            TimezoneInfo::Fixed(19800)
        ));
        assert!(parse_timezone("Venus/Maxwell").is_err());
    }

    #[test]
    fn test_parse_timestamp_rejects_malformed_input() {
        for bad in [
            "2009-02-13 23:31:30Z",
            "2009-02-13T23:31Z",
            "2009-02-30T00:00:00Z",
            "2009-02-13T24:00:00Z",
            "2009-02-13T23:31:60Z",
            "2009-02-13T23:31:30.Z",
            "2009-02-13T23:31:30.1234567890Z",
            "2009-02-13T23:31:30+0100",
            "2009-02-13T23:31:30",
            "2009-02-13T23:31:30Zé",
            "é009-02-13T23:31:30Z",
        ] {
            assert!(parse_timestamp(bad).is_err(), "{bad}");
        }
        assert_eq!(
            parse_timestamp("2000-02-29t00:00:00.5z").unwrap(),
            Timestamp::new(951782400, 500_000_000)
        );
        assert_eq!(
            parse_timestamp("0001-01-01T00:00:00Z").unwrap().seconds,
            Timestamp::MIN_SECONDS
        );
    }

    #[test]
    fn test_civil_fields_before_the_epoch() {
        let dt = CivilDateTime::from_unix(-1, 0).unwrap();
        assert_eq!(
            (dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second),
            (1969, 12, 31, 23, 59, 59)
        );
        assert_eq!((dt.weekday, dt.ordinal0), (3, 364));
    }

    #[test]
    fn test_parse_timezone_offset() {
        let tz = parse_timezone("+05:30").unwrap();
        assert!(matches!(tz, TimezoneInfo::Fixed(_)));
    }

    #[test]
    fn test_parse_timezone_offset_no_sign() {
        let tz = parse_timezone("05:30").unwrap();
        assert!(matches!(tz, TimezoneInfo::Fixed(_)));
    }

    #[test]
    fn test_timestamp_component_extract() {
        let ts = Timestamp::new(1234567890, 0);
        let dt = ts.to_datetime_utc().unwrap();

        assert_eq!(TimestampComponent::FullYear.extract(&dt), 2009);
        assert_eq!(TimestampComponent::Month.extract(&dt), 1); // February = 1 (0-indexed)
        assert_eq!(TimestampComponent::Date.extract(&dt), 13);
        assert_eq!(TimestampComponent::DayOfMonth.extract(&dt), 12); // 0-indexed
        assert_eq!(TimestampComponent::Hours.extract(&dt), 23);
        assert_eq!(TimestampComponent::Minutes.extract(&dt), 31);
        assert_eq!(TimestampComponent::Seconds.extract(&dt), 30);
    }

    #[test]
    fn test_day_of_week() {
        // 2009-02-13 was a Friday
        let ts = Timestamp::new(1234567890, 0);
        let dt = ts.to_datetime_utc().unwrap();
        assert_eq!(TimestampComponent::DayOfWeek.extract(&dt), 5); // Friday = 5 (Sun=0)
    }
}
