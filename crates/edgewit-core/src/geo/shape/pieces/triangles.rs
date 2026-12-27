//! Areas cut into triangles, by clipping their ears.

use std::collections::{HashMap, VecDeque};

use earcut::Earcut;
use num_traits::AsPrimitive;

use super::{Corner, Piece, by_turn, crossing, steps};
use crate::{
    error::IndexError,
    geo::shape::rings::{Spot, edges},
};

/// How many rings that meet in a place are looked at.
const SHARED: usize = 16;

/// Adds the triangles of the area between the first of `rings` and the others, its holes.
///
/// # Errors
///
/// OpenSearch's for edges that cross.
pub(super) fn area(rings: &[Vec<Spot>], out: &mut Vec<Piece>) -> Result<(), IndexError> {
    let mut rings: Vec<Vec<[i64; 2]>> = rings.iter().map(|ring| stepped(&bent(ring))).collect();
    let Some(shell) = rings.first() else {
        return Ok(());
    };
    if twice_area(shell) == 0 {
        // Too small or too thin for the steps: what is left is its edge, unless its sides cross.
        if !is_straight(shell) {
            return Err(crossing());
        }
        let mut sides: Vec<_> = edges(shell).collect();
        if let [point] = shell.as_slice() {
            sides = vec![(*point, *point)];
        }
        for (from, to) in sides {
            turned(&[(from, true), (to, false)], out);
        }
        return Ok(());
    }
    rings.retain(|ring| twice_area(ring) != 0);
    for ([a, b, c], sides) in of(&rings)? {
        turned(&[(a, sides[0]), (b, sides[1]), (c, sides[2])], out);
    }
    Ok(())
}

/// The corners of a triangle, and which of its sides, from each corner to the next, are edges of the area.
type Cut = ([[i64; 2]; 3], [bool; 3]);

/// The triangles of the area between the first of `rings` and the others, its holes.
///
/// # Errors
///
/// OpenSearch's for edges that cross.
pub(super) fn of(rings: &[Vec<[i64; 2]>]) -> Result<Vec<Cut>, IndexError> {
    if crossing::is_in(rings) {
        return Err(crossing());
    }
    let (area, triangles) = match cut(rings) {
        Some(found) => found,
        None => cut(&joined(rings)).ok_or_else(crossing)?,
    };
    let told = triangles.into_iter().map(|corners| {
        let [a, b, c] = corners;
        let sides = [(a, b), (b, c), (c, a)].map(|(from, to)| area.has_edge(from, to));
        (corners.map(|at| area.spots[at]), sides)
    });
    Ok(told.collect())
}

/// The triangles of `rings`; `None` when they do not cover the area.
fn cut(rings: &[Vec<[i64; 2]>]) -> Option<(Area, Vec<[usize; 3]>)> {
    let area = Area::of(rings);
    let triangles = area.triangles();
    area.is_covered(rings, &triangles)
        .then_some((area, triangles))
}

/// `rings` with a corner in the outer edge wherever one of a hole lies on it. Rounded to the steps, that corner may be
/// just outside, where no triangle reaches it.
fn joined(rings: &[Vec<[i64; 2]>]) -> Vec<Vec<[i64; 2]>> {
    let Some((shell, holes)) = rings.split_first() else {
        return Vec::new();
    };
    let mut outer = Vec::with_capacity(shell.len());
    for (from, to) in edges(shell) {
        outer.push(from);
        let mut on_it: Vec<(f64, [i64; 2])> = holes
            .iter()
            .flatten()
            .filter_map(|spot| Some((share(from, to, *spot)?, *spot)))
            .collect();
        on_it.sort_by(|(a, _), (b, _)| a.total_cmp(b));
        outer.extend(on_it.into_iter().map(|(_, spot)| spot));
    }
    let holes = holes.iter().cloned();
    std::iter::once(outer).chain(holes).collect()
}

/// How far along the segment `spot` is, from 0 to 1, when it is between the ends and at most two steps beside it.
fn share(from: [i64; 2], to: [i64; 2], spot: [i64; 2]) -> Option<f64> {
    let way = |to: [i64; 2]| -> [f64; 2] { [(to[0] - from[0]).as_(), (to[1] - from[1]).as_()] };
    let ([x, y], [along, up]) = (way(spot), way(to));
    let length = along * along + up * up;
    let share = (x * along + y * up) / length;
    let beside = (x * up - y * along).abs() / length.sqrt();
    (share > 0.0 && share < 1.0 && beside <= 2.0).then_some(share)
}

fn crossing() -> IndexError {
    IndexError::illegal_argument("Unable to Tessellate shape. Possible malformed shape detected.")
}

/// Whether the places lie on one line.
pub(super) fn is_straight(ring: &[[i64; 2]]) -> bool {
    let Some((first, rest)) = ring.split_first() else {
        return true;
    };
    rest.windows(2)
        .all(|pair| cross(*first, pair[0], pair[1]) == 0)
}

/// Adds a segment or a triangle, in range.
fn turned(corners: &[Corner<i64>], out: &mut Vec<Piece>) {
    let mut parts = Vec::new();
    by_turn(corners, &mut parts);
    for part in parts {
        match part.as_slice() {
            [(from, _), (to, _)] => out.push(Piece::segment(*from, *to)),
            [first, rest @ ..] => {
                let last = rest.len().saturating_sub(2);
                for (index, pair) in rest.windows(2).enumerate() {
                    if let [second, third] = pair {
                        let sides = [index == 0 && first.1, second.1, index == last && third.1];
                        out.push(Piece::Triangle([first.0, second.0, third.0], sides));
                    }
                }
            }
            [] => {}
        }
    }
}

/// The places where a ring bends, compared before they are rounded: one on the way, or at the tip of a spike, is left out.
/// A ring that is a line stays as it is.
pub(super) fn bent(ring: &[Spot]) -> Vec<Spot> {
    let mut spots: VecDeque<Spot> = VecDeque::with_capacity(ring.len());
    for spot in ring {
        while spots.len() > 1 && is_on_the_way(&spots, spots.len() - 1, *spot) {
            spots.pop_back();
        }
        spots.push_back(*spot);
    }
    while spots.len() > 2 {
        if is_on_the_way(&spots, spots.len() - 1, spots[0]) {
            spots.pop_back();
        } else if is_on_the_way(&spots, 0, spots[1]) {
            spots.pop_front();
        } else {
            return spots.into();
        }
    }
    ring.to_vec()
}

/// Whether the ring goes straight on, or straight back, from the place at `at` to `next`.
fn is_on_the_way(spots: &VecDeque<Spot>, at: usize, next: Spot) -> bool {
    let [a, b] = [spots[(at + spots.len() - 1) % spots.len()], spots[at]];
    let turn = (b[1] - a[1]) * (next[0] - b[0]) - (b[0] - a[0]) * (next[1] - b[1]);
    turn.abs() <= 0.0
}

/// The places of a ring in steps.
fn stepped(ring: &[Spot]) -> Vec<[i64; 2]> {
    without_repeats(ring.iter().map(|[x, y]| [steps(*x, 0), steps(*y, 1)]))
}

/// The places of a ring without those that the place before falls together with.
pub(super) fn without_repeats(ring: impl Iterator<Item = [i64; 2]>) -> Vec<[i64; 2]> {
    let mut spots: Vec<[i64; 2]> = ring.collect();
    spots.dedup();
    if spots.len() > 1 && spots.first() == spots.last() {
        spots.pop();
    }
    spots
}

fn cross(a: [i64; 2], b: [i64; 2], c: [i64; 2]) -> i128 {
    let by = |from: i64, to: i64| i128::from(to - from);
    by(a[0], b[0]) * by(a[1], c[1]) - by(a[0], c[0]) * by(a[1], b[1])
}

pub(super) fn twice_area(ring: &[[i64; 2]]) -> i128 {
    let sum: i128 = edges(ring).map(|(a, b)| cross([0, 0], a, b)).sum();
    sum.abs()
}

/// The places of every ring in one list, and which of them each ring has.
struct Area {
    spots: Vec<[i64; 2]>,
    /// The first place of each ring, and the one after its last.
    rings: Vec<(usize, usize)>,
    /// Where in the list each place is.
    alike: HashMap<[i64; 2], Vec<usize>>,
}

impl Area {
    fn of(rings: &[Vec<[i64; 2]>]) -> Self {
        let mut spots = Vec::new();
        let mut bounds = Vec::new();
        for ring in rings {
            let from = spots.len();
            spots.extend_from_slice(ring);
            bounds.push((from, spots.len()));
        }
        let mut alike: HashMap<_, Vec<usize>> = HashMap::new();
        for (index, spot) in spots.iter().enumerate() {
            alike.entry(*spot).or_default().push(index);
        }
        Self {
            spots,
            rings: bounds,
            alike,
        }
    }

    /// The corners of the triangles, by their place in the list.
    fn triangles(&self) -> Vec<[usize; 3]> {
        // From the first place on, the steps have a double each.
        let origin = self.spots.first().copied().unwrap_or_default();
        let local = self
            .spots
            .iter()
            .map(|[x, y]| -> [f64; 2] { [(x - origin[0]).as_(), (y - origin[1]).as_()] });
        let holes: Vec<usize> = self.rings.iter().skip(1).map(|(from, _)| *from).collect();
        let mut found = Vec::new();
        Earcut::new().earcut(local, &holes, &mut found);
        let corners = found
            .chunks_exact(3)
            .filter_map(|chunk| chunk.try_into().ok());
        corners.collect()
    }

    /// Whether the triangles are as large as the area, which they are not when edges cross. Up to a ten-thousandth is let
    /// pass: places that nearly lie on a line fall out.
    fn is_covered(&self, rings: &[Vec<[i64; 2]>], triangles: &[[usize; 3]]) -> bool {
        let mut areas = rings.iter().map(|ring| twice_area(ring));
        let shell = areas.next().unwrap_or_default();
        let wanted = shell - areas.sum::<i128>();
        let got: i128 = triangles
            .iter()
            .map(|corners| {
                let [a, b, c] = corners.map(|at| self.spots[at]);
                cross(a, b, c).abs()
            })
            .sum();
        let slack = i128::try_from(self.spots.len()).unwrap_or(i128::MAX) << 14;
        (wanted - got).abs() <= shell / 10_000 + slack.min(shell / 2)
    }

    /// Whether the way between two places runs along a ring: they are next to each other, but for places on the way. A
    /// place of a hole may be one of the outer edge as well.
    fn has_edge(&self, from: usize, to: usize) -> bool {
        let at = |place: usize| {
            let alike = self.alike.get(&self.spots[place]);
            alike.into_iter().flatten().take(SHARED)
        };
        at(from).any(|from| at(to).any(|to| self.is_along(*from, *to)))
    }

    fn is_along(&self, from: usize, to: usize) -> bool {
        let of = self.rings.partition_point(|(_, end)| *end <= from);
        self.rings
            .get(of)
            .filter(|(first, end)| (*first..*end).contains(&to))
            .is_some_and(|ring| self.runs(*ring, from, to) || self.runs(*ring, to, from))
    }

    fn runs(&self, (first, end): (usize, usize), from: usize, to: usize) -> bool {
        let next = |at: usize| if at + 1 == end { first } else { at + 1 };
        let mut at = next(from);
        while at != to {
            let [a, b, c] = [from, at, to].map(|at| self.spots[at]);
            let is_between =
                |axis: usize| (a[axis].min(c[axis])..=a[axis].max(c[axis])).contains(&b[axis]);
            if at == from || cross(a, b, c) != 0 || !is_between(0) || !is_between(1) {
                return false;
            }
            at = next(at);
        }
        true
    }
}

#[cfg(test)]
mod tests;
