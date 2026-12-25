//! What `geo_distance`, `geohash_grid` and `geotile_grid` make of a point: how far away it is, or its cell.

use crate::{
    aggs::{
        grid::Cells,
        request::{Agg, AggKind},
        values::Val,
    },
    geo::distance::Distance,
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
}
