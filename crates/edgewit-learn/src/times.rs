//! The column of a table that says when a row was.

use crate::{
    Fault,
    frame::{Cell, Frame},
};

/// Where the times are, and how they are written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Times {
    pub field: String,
    /// The pattern of times that are texts, and the zone that they are in.
    pub format: String,
    pub zone: String,
}

fn fault(reason: String) -> Fault {
    Fault::new(500, "m_l_validation_exception", reason)
}

impl Times {
    fn place(&self, frame: &Frame) -> Option<usize> {
        let mut names = frame.columns.iter().map(|(name, _)| name);
        names.position(|name| *name == self.field)
    }

    /// Turns the times of `frame` that are texts into milliseconds since 1970, which `read` finds in a text.
    ///
    /// # Errors
    ///
    /// One cannot be read.
    pub fn read(&self, frame: &mut Frame, read: impl Fn(&str) -> Option<i64>) -> Result<(), Fault> {
        let Some(at) = self.place(frame) else {
            return Ok(());
        };
        for cell in frame.rows.iter_mut().filter_map(|row| row.get_mut(at)) {
            if let Cell::Text(text) = cell {
                let time = read(text);
                let time =
                    time.ok_or_else(|| fault(format!("Failed to parse timestamp {text}")))?;
                *cell = Cell::Whole("LONG", time);
            }
        }
        if frame.columns[at].1 == "STRING" {
            frame.columns[at].1 = "LONG";
        }
        Ok(())
    }

    /// The times of `frame`, and its other columns.
    pub(crate) fn take(&self, frame: &Frame) -> Result<(Vec<i64>, Frame), Fault> {
        let at = self.place(frame).ok_or_else(|| {
            let field = &self.field;
            Fault::argument(format!("The rows have no time field [{field}]"))
        })?;
        let (rest, times) = frame.split(at)?;
        let times = times.into_iter().map(|time| match time {
            Cell::Whole("LONG", time) => Ok(time),
            other => Err(fault(format!(
                "Wrong data type of time field. Should use LONG or STRING, but got {}",
                other.kind()
            ))),
        });
        Ok((times.collect::<Result<_, _>>()?, rest))
    }
}

#[cfg(test)]
mod tests;
