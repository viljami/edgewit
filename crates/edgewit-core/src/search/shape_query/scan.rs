//! The documents whose shapes lie so to the parts of a query, read one after the other: the box around a document's shapes
//! first, and the shapes themselves only when it may match.

use std::sync::Arc;

use tantivy::{
    DocId, DocSet, Score, SegmentReader, TERMINATED,
    query::{EnableScoring, Explanation, Query, Scorer, Weight},
};

use crate::{
    geo::{
        bounds::Bounds,
        shape::{
            Surface,
            area::Area,
            cells::Cells,
            pieces::{self, Piece},
            query::Relation,
        },
    },
    search::column::Columns,
    stop::Pace,
    store::{NORMS, SIDES},
};

#[derive(Debug, Clone)]
pub struct ShapesQuery {
    path: String,
    wanted: Wanted,
    on: Surface,
}

/// Which shapes match.
#[derive(Debug, Clone)]
enum Wanted {
    /// Those that lie so to the parts of a shape.
    Parts(Arc<[Area]>, Relation),
    /// Those that a grid counts in a cell, when they have a place in the box.
    Cell(Cells, i64, Option<Bounds>),
}

impl ShapesQuery {
    #[must_use]
    pub fn new(path: &str, parts: Vec<Area>, relation: Relation, on: Surface) -> Self {
        Self {
            path: path.to_owned(),
            wanted: Wanted::Parts(parts.into(), relation),
            on,
        }
    }

    /// The shapes on the Earth that `cells` counts in `cell`, with a place in `bounds`.
    #[must_use]
    pub fn in_cell(path: &str, cells: Cells, cell: i64, bounds: Option<Bounds>) -> Self {
        Self {
            path: path.to_owned(),
            wanted: Wanted::Cell(cells, cell, bounds),
            on: Surface::Globe,
        }
    }
}

impl Query for ShapesQuery {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

impl Weight for ShapesQuery {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        let side = |side: &str| Columns::open_in(reader, NORMS, &format!("{}{side}", self.path));
        let [west, east, south, north] = SIDES.map(side);
        let mut scan = ShapeScan {
            query: self.clone(),
            shapes: Columns::open_in(reader, NORMS, &self.path)?,
            sides: [west?, east?, south?, north?],
            max_doc: reader.max_doc(),
            doc: 0,
            boost,
            pace: Pace::default(),
        };
        scan.find_from(0);
        Ok(Box::new(scan))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let matched = self.scorer(reader, 1.0)?.seek(doc) == doc;
        Ok(Explanation::new(
            "a shape that lies so to that of the query",
            if matched { 1.0 } else { 0.0 },
        ))
    }
}

struct ShapeScan {
    query: ShapesQuery,
    shapes: Columns,
    /// The west, east, south and north of each shape.
    sides: [Columns; 4],
    max_doc: DocId,
    doc: DocId,
    boost: Score,
    pace: Pace,
}

impl ShapeScan {
    /// The box around the shapes of `doc`; `None` without a shape.
    fn bounds(&self, doc: DocId) -> Option<[f64; 4]> {
        let mut out = [0; 4];
        for (index, column) in self.sides.iter().enumerate() {
            let steps = column.only_i64()?.values_for_doc(doc);
            // West and south are the least, east and north the greatest.
            let step = if index % 2 == 0 {
                steps.min()
            } else {
                steps.max()
            };
            out[index] = i32::try_from(step?).ok()?;
        }
        let [west, east, south, north] = out;
        let on = self.query.on;
        let ([west, south], [east, north]) = (on.place([west, south]), on.place([east, north]));
        Some([west, east, south, north])
    }

    fn matches(&self, doc: DocId) -> bool {
        let Some(bounds) = self.bounds(doc) else {
            return false;
        };
        if let Wanted::Parts(parts, relation) = &self.query.wanted
            && !relation.may_hold(parts, bounds)
        {
            return *relation == Relation::Disjoint && !parts.is_empty();
        }
        let texts = self.shapes.texts(doc);
        let pieces: Vec<Piece> = texts.iter().flat_map(|text| pieces::decode(text)).collect();
        match &self.query.wanted {
            Wanted::Parts(parts, relation) => relation.holds(parts, &pieces, self.query.on),
            Wanted::Cell(cells, cell, area) => cells.reaches(*cell, &pieces, area.as_ref()),
        }
    }

    /// Stands on the first match from `doc` on.
    fn find_from(&mut self, mut doc: DocId) -> DocId {
        while doc < self.max_doc && !self.pace.late() {
            if self.matches(doc) {
                self.doc = doc;
                return doc;
            }
            doc += 1;
        }
        self.doc = TERMINATED;
        TERMINATED
    }
}

impl DocSet for ShapeScan {
    fn advance(&mut self) -> DocId {
        if self.doc == TERMINATED {
            return TERMINATED;
        }
        self.find_from(self.doc + 1)
    }

    fn seek(&mut self, target: DocId) -> DocId {
        if self.doc >= target {
            return self.doc;
        }
        self.find_from(target)
    }

    fn doc(&self) -> DocId {
        self.doc
    }

    /// Unknown until read: as large as the segment, so that a conjunction leads with any sparser clause.
    fn size_hint(&self) -> u32 {
        self.max_doc
    }
}

impl Scorer for ShapeScan {
    fn score(&mut self) -> Score {
        self.boost
    }
}
