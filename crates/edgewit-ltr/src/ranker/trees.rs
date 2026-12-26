//! Decision trees whose answers are added up.

use crate::Refusal;

/// How a tree goes on at a split.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Split {
    /// The place of the feature in the set.
    pub feature: usize,
    pub threshold: f32,
    /// The nodes to go on at.
    pub left: usize,
    pub right: usize,
    /// Whether a document without the feature goes to the left.
    pub missing_left: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Node {
    Split(Split),
    Leaf(f32),
}

/// Which scores go to the left of a split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Left {
    /// Those below the threshold.
    Below,
    /// The threshold too.
    UpTo,
}

/// Some trees, whose nodes are all in one list.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Trees {
    nodes: Vec<Node>,
    /// The first node of each tree, and its weight.
    roots: Vec<(usize, f32)>,
    left: Left,
}

impl Trees {
    pub fn new(left: Left) -> Self {
        Self {
            nodes: Vec::new(),
            roots: Vec::new(),
            left,
        }
    }

    /// Adds a node, and gives its place.
    pub fn push(&mut self, node: Node) -> usize {
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    /// Adds the tree that begins at the node `root`.
    pub fn plant(&mut self, root: usize, weight: f32) {
        self.roots.push((root, weight));
    }

    /// Adds a tree whose nodes name each other by their places in `nodes`, and which begins at the first one.
    ///
    /// # Errors
    ///
    /// A split goes on at a node that is not there, or that another one goes on at too.
    pub fn plant_all(&mut self, nodes: Vec<Node>) -> Result<(), Refusal> {
        let start = self.nodes.len();
        let mut is_child = vec![false; nodes.len()];
        for node in &nodes {
            let Node::Split(split) = node else {
                continue;
            };
            for child in [split.left, split.right] {
                // The root is nobody's child, so that no way leads back.
                if child == 0
                    || child >= nodes.len()
                    || std::mem::replace(&mut is_child[child], true)
                {
                    return Err(Refusal::parsing(format!(
                        "Child node reference ID [{child}] is invalid"
                    )));
                }
            }
        }
        if nodes.is_empty() {
            return Err(Refusal::parsing("Child node reference ID [0] is invalid"));
        }
        self.nodes.extend(nodes.into_iter().map(|node| match node {
            Node::Split(split) => Node::Split(Split {
                left: split.left + start,
                right: split.right + start,
                ..split
            }),
            leaf @ Node::Leaf(_) => leaf,
        }));
        self.plant(start, 1.0);
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.roots.len()
    }

    /// What the trees say together of a document whose features have the scores `features`.
    pub fn sum(&self, features: &[f32]) -> f32 {
        let answers = self.roots.iter();
        answers.fold(0.0, |sum, (root, weight)| {
            sum + weight * self.answer(*root, features)
        })
    }

    fn answer(&self, root: usize, features: &[f32]) -> f32 {
        let mut at = root;
        loop {
            let split = match self.nodes[at] {
                Node::Leaf(output) => return output,
                Node::Split(split) => split,
            };
            let score = features[split.feature];
            let is_left = if score.is_nan() {
                split.missing_left
            } else {
                match self.left {
                    Left::Below => score < split.threshold,
                    Left::UpTo => score <= split.threshold,
                }
            };
            at = if is_left { split.left } else { split.right };
        }
    }
}
