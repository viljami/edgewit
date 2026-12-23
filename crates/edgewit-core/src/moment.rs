//! A moment to the nanosecond, as `date_nanos` fields hold it: as the nanoseconds since 1970, up to
//! 2262-04-11T23:47:16.854775807Z.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/date-nanos/>

use crate::{error::IndexError, java_time::iso, mapping::FieldType};

/// The nanoseconds of a millisecond.
pub const PER_MILLI: i64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    /// Since 1970.
    pub millis: i64,
    /// Past the millisecond.
    pub nanos: u32,
}

/// What the numbers of a date's column count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Millis,
    Nanos,
}

impl Unit {
    /// What the column of `field` counts; `None` when it holds no dates.
    #[must_use]
    pub fn of(field: &FieldType) -> Option<Self> {
        match field {
            FieldType::Date(_) => Some(Self::Millis),
            FieldType::DateNanos(_) => Some(Self::Nanos),
            _ => None,
        }
    }

    /// `moment` as the column holds it.
    ///
    /// # Errors
    ///
    /// Those of [`Moment::in_nanos`].
    pub fn count(self, moment: Moment) -> Result<i64, IndexError> {
        match self {
            Self::Millis => Ok(moment.millis),
            Self::Nanos => moment.in_nanos(),
        }
    }

    /// The moment the column holds as `count`.
    #[must_use]
    pub fn moment(self, count: i64) -> Moment {
        match self {
            Self::Millis => Moment::at(count),
            Self::Nanos => Moment {
                millis: count.div_euclid(PER_MILLI),
                nanos: u32::try_from(count.rem_euclid(PER_MILLI)).unwrap_or(0),
            },
        }
    }
}

impl Moment {
    /// The start of a millisecond.
    #[must_use]
    pub fn at(millis: i64) -> Self {
        Self { millis, nanos: 0 }
    }

    /// The nanoseconds since 1970.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a moment before 1970 or after 2262-04-11T23:47:16.854775807Z.
    pub fn in_nanos(self) -> Result<i64, IndexError> {
        let refused = |why| {
            IndexError::illegal_argument(format!(
                "date[{}] is {why} and cannot be stored in nanosecond resolution",
                iso(self)
            ))
        };
        if self.millis < 0 {
            return Err(refused("before the epoch in 1970"));
        }
        self.millis
            .checked_mul(PER_MILLI)
            .and_then(|nanos| nanos.checked_add(self.nanos.into()))
            .ok_or_else(|| refused("after 2262-04-11T23:47:16.854775807"))
    }
}

/// The nanoseconds since 1970 of `millis`, for a sort that reads a `date` as `date_nanos`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a date before 1970 or after 2262-04-11T23:47:16.854775807Z.
pub fn nanos_of(millis: i64) -> Result<i64, IndexError> {
    let refused = |why| {
        IndexError::illegal_argument(format!(
            "milliSeconds [{millis}] are {why} and cannot be converted to nanoseconds"
        ))
    };
    if millis < 0 {
        return Err(refused("before the epoch in 1970"));
    }
    millis
        .checked_mul(PER_MILLI)
        .ok_or_else(|| refused("after 2262-04-11T23:47:16.854775807"))
}

#[cfg(test)]
mod tests;
