//! Time series as Garmin sends them: lists of `[epoch-ms, value, ...]`.

use jiff::Timestamp;
use serde_json::Value;

use crate::object::{Fields, as_int};

/// One reading in a time series.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Sample {
    /// When it was taken.
    pub at: Timestamp,
    /// The reading; `None` where the device recorded nothing (Garmin sends
    /// `null`, or a negative code such as -1 for "off wrist" in stress).
    pub value: Option<f64>,
}

/// The samples in `fields[name]`, a list of `[epoch-ms, value, ...]`.
/// Rows without a valid time are skipped; negative values count as no
/// reading.
pub(crate) fn pairs(fields: Fields<'_>, name: &str) -> Vec<Sample> {
    let Some(rows) = fields.get(name).and_then(Value::as_array) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let row = row.as_array()?;
            let at = Timestamp::from_millisecond(as_int(row.first()?)?).ok()?;
            let value = row.get(1).and_then(Value::as_f64).filter(|v| *v >= 0.0);
            Some(Sample { at, value })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::object::Object;

    #[test]
    fn reads_rows_and_marks_missing_readings() {
        let o: Object = serde_json::from_value(json!({
            "values": [[1_768_464_000_000_i64, 60], [1_768_464_120_000_i64, null],
                       [1_768_464_240_000_i64, -1], ["bad", 5], [], [1_768_464_360_000_i64, 61.5, "x"]]
        }))
        .unwrap();
        let samples = pairs(o.fields(), "values");
        let values: Vec<Option<f64>> = samples.iter().map(|s| s.value).collect();
        assert_eq!(values, [Some(60.0), None, None, Some(61.5)]);
        assert_eq!(samples[0].at.as_second(), 1_768_464_000);
        assert_eq!(pairs(o.fields(), "absent"), Vec::new());
    }
}
