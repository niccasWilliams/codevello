//! Points in time as they are stored on disk, and the user's local date.

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp, ZonedDateTime};
use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// A moment in UTC, written as RFC 3339.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct UtcTime(Timestamp);

impl UtcTime {
    pub fn now() -> Self {
        Self(Timestamp::now())
    }

    /// `seconds` from now, negative for the past. The number may come from a server, so one that
    /// leaves the calendar ends at its first or last moment.
    pub fn in_seconds(seconds: i64) -> Self {
        let limit = if seconds < 0 {
            Timestamp::MIN
        } else {
            Timestamp::MAX
        };
        let moved = Timestamp::now().checked_add(SignedDuration::from_secs(seconds));
        Self(moved.unwrap_or(limit))
    }
}

impl fmt::Display for UtcTime {
    /// Fractions of a second have 0, 3, 6 or 9 digits. Sessions, audit logs and stored tokens
    /// have always been written this way; the default of `jiff` drops every trailing zero.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digits = match self.0.subsec_nanosecond() {
            0 => 0,
            nanos if nanos % 1_000_000 == 0 => 3,
            nanos if nanos % 1_000 == 0 => 6,
            _ => 9,
        };
        write!(f, "{:.digits$}", self.0)
    }
}

impl Serialize for UtcTime {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for UtcTime {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map(Self).map_err(de::Error::custom)
    }
}

/// Today's date in the time zone of the user's machine.
pub fn local_today() -> Date {
    ZonedDateTime::now().date()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_times_keep_their_format_byte_for_byte() {
        // Written by the releases that used chrono: Linux counts nanoseconds, macOS microseconds.
        let stored = [
            "2026-12-25T09:08:07Z",
            "2026-12-25T09:08:07.500Z",
            "2026-12-25T09:08:07.120Z",
            "2026-12-25T09:08:07.123400Z",
            "2026-12-25T09:08:07.000001Z",
            "2026-12-25T09:08:07.123456700Z",
            "2026-12-25T09:08:07.123456789Z",
            "2026-12-25T09:08:07.000000010Z",
            "1969-12-31T23:59:59.500Z",
        ];
        for text in stored {
            let json = format!("\"{text}\"");
            let time: UtcTime = serde_json::from_str(&json).unwrap();
            assert_eq!(serde_json::to_string(&time).unwrap(), json);
        }
    }

    #[test]
    fn an_offset_is_converted_to_utc_and_other_text_is_refused() {
        let time: UtcTime = serde_json::from_str("\"2026-12-25T01:30:00+02:00\"").unwrap();
        assert_eq!(time.to_string(), "2026-12-24T23:30:00Z");

        for text in ["\"\"", "\"yesterday\"", "\"2026-12-25T09:08:07\"", "1"] {
            assert!(serde_json::from_str::<UtcTime>(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_lifetime_beyond_the_calendar_ends_at_its_limit() {
        assert!(UtcTime::in_seconds(-60) < UtcTime::now());
        assert!(UtcTime::in_seconds(60) > UtcTime::now());
        assert_eq!(UtcTime::in_seconds(i64::MAX), UtcTime(Timestamp::MAX));
        assert_eq!(UtcTime::in_seconds(i64::MIN), UtcTime(Timestamp::MIN));
    }
}
