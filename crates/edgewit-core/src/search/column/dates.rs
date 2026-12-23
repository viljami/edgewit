//! A date's column read in the other unit: a `date_nanos` as milliseconds, as aggregations see it, and a `date` as
//! nanoseconds, as a sort with `numeric_type: date_nanos` does.

use std::sync::Arc;

use tantivy::{SegmentReader, columnar::ColumnValues};

use super::{Columns, NumColumn};
use crate::{
    error::IndexError,
    moment::{PER_MILLI, Unit, nanos_of},
};

impl Columns {
    /// The columns of `path`; its dates, which count in `dates` when it has any, in milliseconds.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn in_millis(
        reader: &SegmentReader,
        path: &str,
        dates: Option<Unit>,
    ) -> tantivy::Result<Self> {
        let columns = Self::open(reader, path)?;
        match dates {
            Some(stored) => Ok(columns.dates(stored, Unit::Millis)?),
            None => Ok(columns),
        }
    }

    /// These columns, whose whole numbers are dates counted in `stored`, counted in `wanted`.
    ///
    /// # Errors
    ///
    /// Those of [`nanos_of`] when the segment holds a date that nanoseconds do not reach.
    pub fn dates(mut self, stored: Unit, wanted: Unit) -> Result<Self, IndexError> {
        let read: fn(i64) -> i64 = match (stored, wanted) {
            (Unit::Nanos, Unit::Millis) => |nanos| nanos.div_euclid(PER_MILLI),
            (Unit::Millis, Unit::Nanos) => |millis| millis.saturating_mul(PER_MILLI),
            _ => return Ok(self),
        };
        for column in &mut self.numbers {
            let NumColumn::I64(column) = column else {
                continue;
            };
            if wanted == Unit::Nanos && column.values.num_vals() > 0 {
                nanos_of(column.min_value())?;
                nanos_of(column.max_value())?;
            }
            let stored = Arc::clone(&column.values);
            column.values = Arc::new(Read { stored, read });
        }
        Ok(self)
    }
}

/// The values of `stored` through `read`, which keeps their order.
struct Read {
    stored: Arc<dyn ColumnValues<i64>>,
    read: fn(i64) -> i64,
}

impl ColumnValues<i64> for Read {
    fn get_val(&self, idx: u32) -> i64 {
        (self.read)(self.stored.get_val(idx))
    }

    fn get_range(&self, start: u64, output: &mut [i64]) {
        self.stored.get_range(start, output);
        for value in output {
            *value = (self.read)(*value);
        }
    }

    fn min_value(&self) -> i64 {
        (self.read)(self.stored.min_value())
    }

    fn max_value(&self) -> i64 {
        (self.read)(self.stored.max_value())
    }

    fn num_vals(&self) -> u32 {
        self.stored.num_vals()
    }
}
