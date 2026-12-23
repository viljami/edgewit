//! The segments of a line or a ring, in a tree by latitude, so that a place or a segment is compared with those beside it
//! only.

use super::{Bounds, Flat, Spot, around_all, is_apart, meet, turn};

#[derive(Debug, Clone, PartialEq)]
pub struct Edges {
    /// By their southern end. The one in the middle of a range of the list has the others of that range below it.
    segments: Vec<(Spot, Spot)>,
    /// The northernmost latitude of each segment and those below it.
    tops: Vec<f64>,
    bounds: Bounds,
    first: Spot,
}

impl Edges {
    #[must_use]
    pub fn of(mut segments: Vec<(Spot, Spot)>) -> Self {
        let first = segments.first().map_or([0.0; 2], |(from, _)| *from);
        let bounds = around_all(segments.iter().flat_map(|(from, to)| [*from, *to]));
        let south = |(from, to): &(Spot, Spot)| from[1].min(to[1]);
        segments.sort_by(|a, b| south(a).total_cmp(&south(b)));
        let mut tops = vec![f64::MIN; segments.len()];
        set_tops(&segments, &mut tops);
        Self {
            segments,
            tops,
            bounds,
            first,
        }
    }

    #[must_use]
    pub const fn bounds(&self) -> Bounds {
        self.bounds
    }

    #[must_use]
    pub const fn first(&self) -> Spot {
        self.first
    }

    /// Whether `test` holds for a segment that reaches between the latitudes `south` and `north`; the others are left out.
    fn any(&self, (south, north): (f64, f64), test: &mut impl FnMut(Spot, Spot) -> bool) -> bool {
        let mut open = vec![(0, self.segments.len())];
        while let Some((start, end)) = open.pop() {
            let middle = usize::midpoint(start, end);
            if start == end || self.tops[middle] < south {
                continue;
            }
            open.push((start, middle));
            let (from, to) = self.segments[middle];
            if from[1].min(to[1]) <= north {
                if from[1].max(to[1]) >= south && test(from, to) {
                    return true;
                }
                open.push((middle + 1, end));
            }
        }
        false
    }

    /// Whether a segment meets one of them; with `strictly`, whether it crosses one.
    #[must_use]
    pub fn are_met(&self, side: (Spot, Spot), strictly: bool) -> bool {
        let bounds = around_all([side.0, side.1]);
        !is_apart(&self.bounds, &bounds)
            && self.any((bounds[2], bounds[3]), &mut |from, to| {
                meet(side, (from, to), strictly)
            })
    }

    /// Whether the place is on one of them.
    #[must_use]
    pub fn have(&self, spot: Spot) -> bool {
        let bounds = around_all([spot]);
        !is_apart(&self.bounds, &bounds)
            && self.any((spot[1], spot[1]), &mut |from, to| {
                !is_apart(&around_all([from, to]), &bounds) && turn(from, to, spot) == 0
            })
    }

    /// Whether a segment crosses one of them, each with its ends more than `slack` to either side of the other.
    #[must_use]
    pub fn are_crossed(&self, (a, b): (Spot, Spot), slack: f64) -> bool {
        let far = |(from, to): (Spot, Spot), spot: Spot| {
            let [along, up] = [to[0] - from[0], to[1] - from[1]];
            ((spot[0] - from[0]) * up - (spot[1] - from[1]) * along) / along.hypot(up)
        };
        let is_cut = |by: (Spot, Spot), one: Spot, other: Spot| {
            let [one, other] = [far(by, one), far(by, other)];
            one.min(other) < -slack && one.max(other) > slack
        };
        self.any((a[1].min(b[1]), a[1].max(b[1])), &mut |c, d| {
            is_cut((c, d), a, b) && is_cut((a, b), c, d)
        })
    }

    /// Whether the place is inside a ring or on it.
    #[must_use]
    pub fn enclose(&self, spot: Spot) -> bool {
        if is_apart(&self.bounds, &around_all([spot])) {
            return false;
        }
        if self.have(spot) {
            return true;
        }
        let mut is_inside = false;
        self.any((spot[1], spot[1]), &mut |from, to| {
            if (from[1] > spot[1]) != (to[1] > spot[1]) {
                let up = from[1] < to[1];
                is_inside ^= (turn(from, to, spot) > 0) == up;
            }
            false
        });
        is_inside
    }

    /// Whether the piece is all inside a ring, on it included.
    #[must_use]
    pub fn cover(&self, piece: &Flat) -> bool {
        piece.corners.iter().all(|spot| self.enclose(*spot))
            && !piece
                .sides()
                .any(|(from, to, _)| self.are_met((from, to), true))
    }

    /// Whether the piece has a place inside a ring or on it.
    #[must_use]
    pub fn touch(&self, piece: &Flat) -> bool {
        piece.corners.iter().any(|spot| self.enclose(*spot))
            || piece.has(self.first())
            || piece
                .sides()
                .any(|(from, to, _)| self.are_met((from, to), false))
    }
}

/// Sets the `tops` of the tree that `segments` are.
fn set_tops(segments: &[(Spot, Spot)], tops: &mut [f64]) -> f64 {
    let middle = segments.len() / 2;
    let Some((from, to)) = segments.get(middle) else {
        return f64::MIN;
    };
    let below = set_tops(&segments[..middle], &mut tops[..middle])
        .max(set_tops(&segments[middle + 1..], &mut tops[middle + 1..]));
    tops[middle] = below.max(from[1]).max(to[1]);
    tops[middle]
}
