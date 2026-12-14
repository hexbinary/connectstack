//! Days on the command line: `YYYY-MM-DD`, `today`, `yesterday`, in this
//! machine's time zone.

use connectstack::{Date, DateRange};
use jiff::Span;

use crate::cache::{self, Ttl};
use crate::fail::CliError;

/// Today in this machine's time zone.
pub(crate) fn today() -> Date {
    jiff::ZonedDateTime::now().date()
}

/// A day from `text`, for the error naming `flag`.
pub(crate) fn day(text: &str, flag: &str) -> Result<Date, CliError> {
    match text.trim() {
        "today" => Ok(today()),
        "yesterday" => today()
            .yesterday()
            .map_err(|err| CliError::invalid_input(flag, err)),
        other => other
            .parse()
            .map_err(|_| CliError::invalid_input(flag, "expected YYYY-MM-DD, today or yesterday")),
    }
}

/// A range from `--from` (default: 29 days before `--to`) and `--to`.
pub(crate) fn range(from: Option<&str>, to: &str) -> Result<DateRange, CliError> {
    let end = day(to, "--to")?;
    let start = match from {
        Some(text) => day(text, "--from")?,
        None => end
            .checked_sub(Span::new().days(29))
            .map_err(|err| CliError::invalid_input("--to", err))?,
    };
    DateRange::new(start, end).map_err(|_| CliError::invalid_input("--from", "is after --to"))
}

/// How long a day's data stays fresh: Garmin revises the last two days as
/// devices sync; older days rarely change.
pub(crate) fn ttl_for(date: Date) -> Ttl {
    match today().yesterday() {
        Ok(yesterday) if date < yesterday => cache::DAY,
        _ => cache::MINUTES_5,
    }
}

/// As [`ttl_for`], by a range's last day.
pub(crate) fn ttl_for_range(range: DateRange) -> Ttl {
    ttl_for(range.end())
}
