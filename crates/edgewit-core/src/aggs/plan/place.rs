//! What `geo_distance`, `geohash_grid` and `geotile_grid` make of a point, how far away it is or its cell, and of a shape:
//! the cells it reaches.

use std::ops::ControlFlow;

use crate::{
    aggs::{
        grid::Cells,
        request::{Agg, AggKind},
        values::Val,
    },
    breaker,
    geo::{
        distance::Distance,
        shape::{
            cells,
            pieces::{self, Piece},
        },
    },
};

#[derive(Debug, Clone)]
pub enum Place {
    Distance(Distance),
    Cell(Cells),
}

impl Place {
    pub(super) fn of(agg: &Agg) -> Option<Self> {
        match &agg.kind {
            AggKind::GeoDistance(rings) => Some(Self::Distance(rings.distance)),
            AggKind::Grid(cells) => Some(Self::Cell(cells.clone())),
            _ => None,
        }
    }

    /// Puts the distance or the cell of each point of `values` in its place. A point outside the box of a grid goes.
    pub fn read(&self, values: &mut Vec<Val>) {
        values.retain_mut(|value| {
            let Val::Point(point) = &*value else {
                // What stands for no value in a `composite` stays so.
                return matches!(value, Val::Nothing);
            };
            *value = match self {
                Self::Distance(distance) => Val::Float(distance.to(point)),
                Self::Cell(cells) => {
                    if cells.bounds.is_some_and(|area| !area.contains(point)) {
                        return false;
                    }
                    Val::Int(cells.grid.cell(point, cells.precision))
                }
            };
            true
        });
    }

    /// Puts the cells that the shape whose pieces are in `values` reaches in their place, as far as the memory for
    /// searches allows.
    pub fn reach(&self, values: &mut Vec<Val>) {
        let Self::Cell(asked) = self else {
            return;
        };
        let shapes = std::mem::take(values);
        let pieces = shapes.iter().flat_map(|value| match value {
            Val::Text(code) => pieces::decode(code),
            _ => Vec::new(),
        });
        let pieces: Vec<Piece> = pieces.collect();
        let cells = cells::Cells {
            grid: asked.grid,
            precision: asked.precision,
        };
        cells.each(&pieces, asked.bounds.as_ref(), &mut |cell| {
            if values.len() == values.capacity() {
                breaker::grew(values.len().max(4) * size_of::<Val>());
            }
            values.push(Val::Int(cell));
            if breaker::tripped() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
    }
}
