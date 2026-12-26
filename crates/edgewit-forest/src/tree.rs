//! A tree of random cuts over the points of one [`Sampler`](crate::sampler::Sampler): each node cuts the box around its
//! points in two, so that a point far from all others is soon alone.

mod nodes;

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

pub use self::nodes::Child;
use self::nodes::Nodes;
use crate::{
    bounds::{Bounds, Sides},
    cut::Cut,
    numbers::is_same,
    points::Points,
    random::Random,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tree {
    root: Option<Child>,
    nodes: Nodes,
    /// How many more times than once a point is there.
    repeated: HashMap<u16, u32>,
    seed: i64,
    #[serde(skip)]
    boxes: Vec<Bounds>,
}

impl Tree {
    pub fn new(seed: i64) -> Self {
        Self {
            root: None,
            nodes: Nodes::default(),
            repeated: HashMap::new(),
            seed,
            boxes: Vec::new(),
        }
    }

    pub const fn root(&self) -> Option<Child> {
        self.root
    }

    /// How many points there are.
    pub fn size(&self) -> u32 {
        self.root.map_or(0, |root| self.count(root))
    }

    /// How many points are below `child`.
    pub fn count(&self, child: Child) -> u32 {
        match child {
            Child::Node(node) => self.nodes.get(node).count,
            Child::Leaf(point) => 1 + self.repeated.get(&point).copied().unwrap_or_default(),
        }
    }

    pub fn cut(&self, node: u16) -> Cut {
        self.nodes.get(node).cut
    }

    /// The child of `node` that `point` is below, and the other.
    pub fn sides(&self, node: u16, point: &[f32]) -> (Child, Child) {
        let node = self.nodes.get(node);
        if node.cut.is_left(point) {
            (node.left, node.right)
        } else {
            (node.right, node.left)
        }
    }

    pub fn children(&self, node: u16) -> (Child, Child) {
        let node = self.nodes.get(node);
        (node.left, node.right)
    }

    /// The box around what is below `child`.
    pub fn bounds<'a>(&'a self, child: Child, points: &'a Points) -> Sides<'a> {
        match child {
            Child::Node(node) => self.boxes[usize::from(node)].sides(),
            Child::Leaf(point) => Sides::point(points.get(point)),
        }
    }

    /// The nodes on the way to `point`, each with the child that is not, and the leaf there.
    pub fn way(&self, root: Child, point: &[f32]) -> (Vec<(u16, Child)>, u16) {
        let mut way = Vec::new();
        let mut child = root;
        loop {
            match child {
                Child::Leaf(leaf) => return (way, leaf),
                Child::Node(node) => {
                    let (next, other) = self.sides(node, point);
                    way.push((node, other));
                    child = next;
                }
            }
        }
    }

    /// Adds the point `index` of `points`. The answer is the point that the tree has for it, an older one if they are the
    /// same.
    pub fn add(&mut self, index: u16, points: &Points) -> u16 {
        let Some(root) = self.root else {
            self.root = Some(Child::Leaf(index));
            return index;
        };
        let point = points.get(index);
        let (mut way, leaf) = self.way(root, point);
        if is_same(points.get(leaf), point) {
            *self.repeated.entry(leaf).or_default() += 1;
            self.grow(&way, point);
            return leaf;
        }
        let (cut, depth, bounds) = self.parting(&way, leaf, point, points);
        // What the new node goes above.
        let child = way
            .get(depth)
            .map_or(Child::Leaf(leaf), |(node, _)| Child::Node(*node));
        way.truncate(depth);
        let new = Child::Leaf(index);
        let (left, right) = if cut.is_left(point) {
            (new, child)
        } else {
            (child, new)
        };
        let node = self.nodes.add(cut, (left, right), self.count(child) + 1);
        self.set_box(node, bounds, point);
        self.replace(way.last().map(|(node, _)| *node), child, Child::Node(node));
        self.grow(&way, point);
        index
    }

    /// Where `point` leaves the points on its `way`: the cut, how many nodes are above it, and the box below it.
    fn parting(
        &mut self,
        way: &[(u16, Child)],
        leaf: u16,
        point: &[f32],
        points: &Points,
    ) -> (Cut, usize, Bounds) {
        let mut random = Random::new(self.seed);
        self.seed = random.long();
        let mut bounds = Bounds::of(points.get(leaf));
        let first = Cut::new(random.double(), point, bounds.sides());
        let mut found = (first, way.len(), bounds.clone());
        for (depth, (_, other)) in way.iter().enumerate().rev() {
            if bounds.sides().contains(point) {
                break;
            }
            bounds.add(self.bounds(*other, points));
            let cut = Cut::new(random.double(), point, bounds.sides());
            if cut.parts(point, bounds.sides()) {
                found = (cut, depth, bounds.clone());
            }
        }
        found
    }

    /// Puts `new` where `parent` has `old`, or at the root.
    fn replace(&mut self, parent: Option<u16>, old: Child, new: Child) {
        match parent {
            None => self.root = Some(new),
            Some(parent) => self.nodes.replace(parent, old, new),
        }
    }

    /// Counts `point` in the nodes on its `way`.
    fn grow(&mut self, way: &[(u16, Child)], point: &[f32]) {
        for (node, _) in way {
            self.nodes.get_mut(*node).count += 1;
            self.boxes[usize::from(*node)].add(Sides::point(point));
        }
    }

    fn set_box(&mut self, node: u16, mut bounds: Bounds, point: &[f32]) {
        bounds.add(Sides::point(point));
        if usize::from(node) < self.boxes.len() {
            self.boxes[usize::from(node)] = bounds;
        } else {
            self.boxes.push(bounds);
        }
    }

    /// Takes the point `index` away, which [`Tree::add`] answered.
    pub fn remove(&mut self, index: u16, points: &Points) {
        let Some(root) = self.root else {
            return;
        };
        let point = points.get(index);
        let (mut way, leaf) = self.way(root, point);
        if let Some(more) = self.repeated.get_mut(&leaf) {
            *more -= 1;
            if *more == 0 {
                self.repeated.remove(&leaf);
            }
        } else if let Some((parent, other)) = way.pop() {
            let above = way.last().map(|(node, _)| *node);
            self.replace(above, Child::Node(parent), other);
            self.nodes.remove(parent);
        } else {
            self.root = None;
        }
        let mut is_inside = false;
        for (node, _) in way.iter().rev() {
            self.nodes.get_mut(*node).count -= 1;
            is_inside = is_inside || self.boxes[usize::from(*node)].sides().is_around(point);
            if !is_inside {
                self.boxes[usize::from(*node)] = self.joined(*node, points);
            }
        }
    }

    /// The box around the two children of `node`.
    fn joined(&self, node: u16, points: &Points) -> Bounds {
        let (left, right) = self.children(node);
        let mut bounds = self.bounds(left, points).owned();
        bounds.add(self.bounds(right, points));
        bounds
    }

    /// Finds the boxes again that [`Tree::rest`] let go.
    pub fn wake(&mut self, points: &Points) {
        if !self.boxes.is_empty() {
            return;
        }
        self.boxes = vec![Bounds::of(&[]); self.nodes.len()];
        let mut order: Vec<u16> = Vec::new();
        let mut below: Vec<Child> = self.root.into_iter().collect();
        while let Some(child) = below.pop() {
            if let Child::Node(node) = child {
                order.push(node);
                let (left, right) = self.children(node);
                below.extend([left, right]);
            }
        }
        for node in order.into_iter().rev() {
            self.boxes[usize::from(node)] = self.joined(node, points);
        }
    }

    /// Lets the boxes go, most of what a tree takes in memory.
    pub fn rest(&mut self) {
        self.boxes = Vec::new();
    }
}
