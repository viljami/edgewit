//! The places that documents have in a `geo_point` field, read from the texts of its column ([`crate::geo`]).

use tantivy::{DocId, columnar::StrColumn};

use super::Columns;
use crate::{breaker, geo::Point, stop::Pace};

/// The points of a segment are all read once one in so many of them has been asked for. Reading one alone takes about as
/// long as reading 50 in a row.
const PART: usize = 64;

/// The points read so far of one column.
#[derive(Debug)]
pub enum Points {
    /// None is kept: each text is read when a document has it.
    Nothing,
    /// Points that documents had so far, each read alone.
    Counted(usize),
    /// Every point, by its ordinal, in the steps of [`Point::steps`].
    All(Vec<(i32, i32)>),
}

impl Default for Points {
    fn default() -> Self {
        Self::Counted(0)
    }
}

impl Points {
    /// The places of `doc` in `columns`, as OpenSearch reads them.
    pub fn of(&mut self, columns: &Columns, doc: DocId) -> Vec<Point> {
        let Some(column) = columns.only_text() else {
            return read(columns, doc);
        };
        if let Self::Counted(count) = self {
            *count += 1;
            if *count > column.num_terms() / PART {
                *self = all(column).map_or(Self::Nothing, Self::All);
            }
        }
        let Self::All(points) = self else {
            return read(columns, doc);
        };
        let at = |ord| points.get(usize::try_from(ord).ok()?);
        let steps = column.term_ords(doc).filter_map(at);
        steps.map(|steps| Point::at(*steps)).collect()
    }
}

fn read(columns: &Columns, doc: DocId) -> Vec<Point> {
    let texts = columns.texts(doc).into_iter();
    texts
        .filter_map(|text| Some(Point::from_indexed(&text)?.stored()))
        .collect()
}

/// Every point of `column`, or none when the search has no time left or the column cannot be read.
fn all(column: &StrColumn) -> Option<Vec<(i32, i32)>> {
    breaker::grew(column.num_terms() * size_of::<(i32, i32)>());
    let mut points = Vec::with_capacity(column.num_terms());
    let mut stream = column.dictionary().stream().ok()?;
    let mut pace = Pace::default();
    while stream.advance() {
        if pace.late() {
            return None;
        }
        let text = std::str::from_utf8(stream.key()).ok()?;
        points.push(Point::from_indexed(text)?.steps());
    }
    Some(points)
}

#[cfg(test)]
mod tests;
