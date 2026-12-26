//! The nodes of a tree, by number.

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};

use crate::cut::Cut;

/// What is below a node: another one, or a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Child {
    Node(u16),
    Leaf(u16),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    pub cut: Cut,
    pub left: Child,
    pub right: Child,
    /// How many points are below.
    pub count: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Nodes {
    all: Vec<Node>,
    free: Vec<u16>,
}

impl Nodes {
    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn get(&self, node: u16) -> &Node {
        &self.all[usize::from(node)]
    }

    pub fn get_mut(&mut self, node: u16) -> &mut Node {
        &mut self.all[usize::from(node)]
    }

    pub fn add(&mut self, cut: Cut, (left, right): (Child, Child), count: u32) -> u16 {
        let new = Node {
            cut,
            left,
            right,
            count,
        };
        if let Some(node) = self.free.pop() {
            self.all[usize::from(node)] = new;
            return node;
        }
        self.all.push(new);
        (self.all.len() - 1).as_()
    }

    /// Forgets `node`, whose number the next one gets.
    pub fn remove(&mut self, node: u16) {
        self.free.push(node);
    }

    /// Puts `new` where `parent` has `old`.
    pub fn replace(&mut self, parent: u16, old: Child, new: Child) {
        let parent = &mut self.all[usize::from(parent)];
        if parent.left == old {
            parent.left = new;
        } else {
            parent.right = new;
        }
    }
}
