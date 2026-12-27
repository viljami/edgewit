//! How much each dimension of a point makes it unusual, for being too high or too low.

use super::{damp, normal, seen, unseen};
use crate::{
    blame::Blame,
    bounds::{Bounds, Sides},
    numbers::count,
    points::Points,
    tree::{Child, Tree},
};

/// How far a point is outside of a box.
struct Outside {
    /// By dimension: how far above, and below.
    gaps: Vec<(f64, f64)>,
    /// The sum of the gaps.
    sum: f64,
    /// The sum of the sides of the box with the point.
    size: f64,
}

impl Outside {
    /// `inside` says of each dimension whether the point was inside a smaller box already, and is updated.
    fn new(sides: Sides, point: &[f32], inside: &mut [bool]) -> Self {
        let mut outside = Self {
            gaps: Vec::with_capacity(point.len()),
            sum: 0.0,
            size: 0.0,
        };
        for (((least, most), at), inside) in sides.each().zip(point).zip(inside) {
            let (lower, higher) = (least.min(*at), most.max(*at));
            outside.size += f64::from(higher - lower);
            let mut gaps = (0.0, 0.0);
            if !*inside {
                gaps = (
                    f64::from(higher) - f64::from(most),
                    f64::from(least) - f64::from(lower),
                );
                *inside = gaps.0 + gaps.1 <= 0.0;
                outside.sum += gaps.0 + gaps.1;
            }
            outside.gaps.push(gaps);
        }
        outside
    }
}

pub fn blame(tree: &Tree, points: &Points, point: &[f32]) -> Blame {
    let mut blame = Blame::none(point.len());
    let Some(root) = tree.root() else {
        return blame;
    };
    let (way, leaf) = tree.way(root, point);
    let mut inside = vec![false; point.len()];
    let leaf = Child::Leaf(leaf);
    let outside = Outside::new(tree.bounds(leaf, points), point, &mut inside);
    // A point that the tree has is held against the others.
    let is_there = outside.size <= 0.0;
    let mut score = unseen(way.len());
    if is_there {
        let times = tree.count(leaf);
        score = damp(times, tree.size()) * seen(way.len(), times);
        blame.fill(score / (2.0 * count(point.len())));
        inside.fill(false);
    } else {
        blame.set(|dimension| {
            let (above, below) = outside.gaps[dimension];
            (score * above / outside.size, score * below / outside.size)
        });
    }
    let mut others: Option<Bounds> = None;
    for (depth, (node, other)) in way.iter().enumerate().rev() {
        let outside = if is_there {
            let sides = tree.bounds(*other, points);
            let joined = others.get_or_insert_with(|| sides.owned());
            joined.add(sides);
            Outside::new(joined.sides(), point, &mut inside)
        } else {
            let sides = tree.bounds(Child::Node(*node), points);
            Outside::new(sides, point, &mut inside)
        };
        let parted = outside.sum / outside.size;
        if parted <= 0.0 {
            break;
        }
        let new = unseen(depth);
        blame.update(|dimension, (high, low)| {
            let (above, below) = outside.gaps[dimension];
            (
                above / outside.size * new + (1.0 - parted) * high,
                below / outside.size * new + (1.0 - parted) * low,
            )
        });
    }
    if is_there && !way.is_empty() {
        blame.scale_to(score);
    }
    blame.update(|_, (high, low)| (normal(high, tree.size()), normal(low, tree.size())));
    blame
}
