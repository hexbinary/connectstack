//! Calendar dates and ranges of them.
//!
//! Garmin's daily data is keyed by the account's local calendar date, with
//! no time zone. [`Date`] is jiff's civil date, re-exported so a caller
//! does not need jiff to use connectstack.

use std::fmt;

pub use jiff::civil::Date;

use crate::Error;

/// Days from `start` to `end`, both included; `start` is never after
/// `end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateRange {
    start: Date,
    end: Date,
}

impl DateRange {
    /// The days from `start` to `end`, both included.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidRequest`] if `start` is after `end`.
    pub fn new(start: Date, end: Date) -> Result<Self, Error> {
        if start > end {
            return Err(Error::InvalidRequest {
                reason: "a date range must not start after it ends",
            });
        }
        Ok(Self { start, end })
    }

    /// One day.
    #[must_use]
    pub fn day(date: Date) -> Self {
        Self {
            start: date,
            end: date,
        }
    }

    /// The first day.
    #[must_use]
    pub fn start(&self) -> Date {
        self.start
    }

    /// The last day.
    #[must_use]
    pub fn end(&self) -> Date {
        self.end
    }
}

impl fmt::Display for DateRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}..{}", self.start, self.end)
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn a_range_cannot_run_backwards() {
        let range = DateRange::new(date(2026, 1, 1), date(2026, 1, 31)).unwrap();
        assert_eq!(range.to_string(), "2026-01-01..2026-01-31");
        assert!(DateRange::new(date(2026, 2, 1), date(2026, 1, 31)).is_err());
        let day = DateRange::day(date(2026, 3, 4));
        assert_eq!(day.start(), day.end());
    }
}
