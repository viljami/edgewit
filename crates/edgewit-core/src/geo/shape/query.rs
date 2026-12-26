//! What a `geo_shape` or an `xy_shape` query compares the shapes of documents with.

use super::{
    Geometry, Path, Surface,
    area::{Area, Flat, Holds},
    in_range,
    pieces::{Piece, degrees},
    rings,
};
use crate::{error::IndexError, geo::Point};

mod parts;
mod plane;

pub use parts::{boxed, boxes, parts, ring_of};
pub use plane::plane_parts;

/// How a document's shape lies to the query's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Relation {
    /// They have a place in common.
    #[default]
    Intersects,
    /// They have none.
    Disjoint,
    /// The document's is all in the query's.
    Within,
    /// The query's is all in the document's.
    Contains,
}

impl Relation {
    /// The relation that a query names.
    #[must_use]
    pub fn named(text: &str) -> Option<Self> {
        Some(match text.to_lowercase().as_str() {
            "intersects" => Self::Intersects,
            "disjoint" => Self::Disjoint,
            "within" => Self::Within,
            "contains" => Self::Contains,
            _ => return None,
        })
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Intersects => "intersects",
            Self::Disjoint => "disjoint",
            Self::Within => "within",
            Self::Contains => "contains",
        }
    }

    /// Whether a document whose pieces have these `bounds` (west, east, south and north) may match, or, for
    /// [`Disjoint`](Self::Disjoint), may not.
    #[must_use]
    pub fn may_hold(self, parts: &[Area], bounds: [f64; 4]) -> bool {
        let meets = |part: &Area| {
            let [west, east, south, north] = part.bounds();
            west <= bounds[1] && east >= bounds[0] && south <= bounds[3] && north >= bounds[2]
        };
        match self {
            Self::Contains => !parts.is_empty() && parts.iter().all(meets),
            _ => parts.iter().any(meets),
        }
    }

    /// Whether the `pieces` of a document lie so to the `parts` of the query.
    #[must_use]
    pub fn holds(self, parts: &[Area], pieces: &[Piece], on: Surface) -> bool {
        let pieces: Vec<Flat> = pieces.iter().map(|piece| Flat::of(piece, on)).collect();
        let meets = |piece: &Flat| parts.iter().any(|part| part.intersects(piece));
        match self {
            Self::Intersects => pieces.iter().any(meets),
            Self::Disjoint => !parts.is_empty() && !pieces.iter().any(meets),
            Self::Within => pieces
                .iter()
                .all(|piece| parts.iter().any(|part| part.covers(piece))),
            Self::Contains => parts.iter().all(|part| {
                let mut is_held = false;
                for piece in &pieces {
                    match part.is_held_by(piece) {
                        Holds::Never => return false,
                        Holds::Perhaps => is_held = true,
                        Holds::Apart => {}
                    }
                }
                is_held
            }),
        }
    }
}
