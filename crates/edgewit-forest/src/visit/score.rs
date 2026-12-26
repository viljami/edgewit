//! How unusual a point is.

use super::{damp, normal, seen, unseen};
use crate::{
    numbers::is_same,
    points::Points,
    tree::{Child, Tree},
};

pub fn score(tree: &Tree, points: &Points, point: &[f32]) -> f64 {
    let Some(root) = tree.root() else {
        return 0.0;
    };
    let (way, leaf) = tree.way(root, point);
    if is_same(points.get(leaf), point) {
        let times = tree.count(Child::Leaf(leaf));
        let score = damp(times, tree.size()) * seen(way.len(), times);
        return normal(score, tree.size());
    }
    let mut score = unseen(way.len());
    for (depth, (node, _)) in way.iter().enumerate().rev() {
        let parted = tree.bounds(Child::Node(*node), points).parted(point);
        if parted <= 0.0 {
            break;
        }
        score = parted * unseen(depth) + (1.0 - parted) * score;
    }
    normal(score, tree.size())
}
