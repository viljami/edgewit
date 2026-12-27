//! What the missing values of a point are most likely.

use super::{seen, unseen};
use crate::{
    bounds::Sides,
    points::Points,
    tree::{Child, Tree},
};

/// A point of the tree that is much like the one asked for.
struct Found {
    /// The point with its missing values.
    point: Vec<f32>,
    /// How unusual that would be.
    score: f64,
    /// Whether no node above it was looked at yet.
    is_leaf: bool,
}

/// `point` with the values that `missing` names, as they are in the point of the `tree` that makes it the most usual.
pub fn filled(tree: &Tree, points: &Points, point: &[f32], missing: &[bool]) -> Option<Vec<f32>> {
    let asked = Asked {
        tree,
        points,
        point,
        missing,
    };
    tree.root().map(|root| asked.below(root, 0).point)
}

struct Asked<'a> {
    tree: &'a Tree,
    points: &'a Points,
    point: &'a [f32],
    missing: &'a [bool],
}

impl Asked<'_> {
    fn below(&self, child: Child, depth: usize) -> Found {
        let node = match child {
            Child::Leaf(leaf) => return self.at(leaf, depth),
            Child::Node(node) => node,
        };
        let mut found = if self.missing[usize::from(self.tree.cut(node).dimension)] {
            let (left, right) = self.tree.children(node);
            let (left, right) = (self.below(left, depth + 1), self.below(right, depth + 1));
            if right.score < left.score {
                right
            } else {
                left
            }
        } else {
            let (next, _) = self.tree.sides(node, self.point);
            self.below(next, depth + 1)
        };
        let sides = self.tree.bounds(child, self.points);
        let parted = if found.is_leaf {
            parted(sides, &found.point)
        } else {
            sides.parted(&found.point)
        };
        found.is_leaf = false;
        if parted > 0.0 {
            found.score = parted * unseen(depth) + (1.0 - parted) * found.score;
        }
        found
    }

    fn at(&self, leaf: u16, depth: usize) -> Found {
        let mut point = self.point.to_vec();
        let mut distance = 0.0;
        let values = point.iter_mut().zip(self.points.get(leaf));
        for ((value, there), is_missing) in values.zip(self.missing) {
            if *is_missing {
                *value = *there;
            } else {
                distance += f64::from((*value - *there).abs());
            }
        }
        let score = match depth {
            _ if distance > 0.0 => unseen(depth),
            0 => 0.0,
            _ => seen(depth, self.tree.count(Child::Leaf(leaf))),
        };
        Found {
            point,
            score,
            is_leaf: true,
        }
    }
}

/// As [`Sides::parted`], but rounded less.
fn parted(sides: Sides, point: &[f32]) -> f64 {
    let (mut size, mut outside) = (0.0, 0.0);
    for ((least, most), at) in sides.each().zip(point) {
        let old = f64::from(most) - f64::from(least);
        let new = f64::from(most.max(*at)) - f64::from(least.min(*at));
        size += new;
        outside += new - old;
    }
    if size <= 0.0 { 0.0 } else { outside / size }
}
