//! Trees as `RankLib` writes them: `<ensemble><tree id="1" weight="0.1"><split>…</split></tree></ensemble>`.

use super::{feature, no_trees, number, wrong};
use crate::{
    Refusal,
    ranker::trees::{Node, Split, Trees},
};

/// How deep a tree is at most.
const DEEPEST: usize = 512;

/// Reads the ensembles in `text`, over `size` features.
pub(super) fn parse(text: &str, size: usize) -> Result<Vec<Trees>, Refusal> {
    let mut tags = Tags { rest: text, size };
    let mut all = Vec::new();
    while !tags.rest.trim().is_empty() {
        tags.expect("ensemble")?;
        let mut trees = no_trees();
        while tags.next_is("tree") {
            let weight = weight(tags.tag()?)?;
            let root = tags.split(&mut trees, DEEPEST)?;
            tags.expect("/tree")?;
            trees.plant(root, weight);
        }
        tags.expect("/ensemble")?;
        if trees.len() == 0 {
            return Err(wrong("an <ensemble> has no <tree>"));
        }
        all.push(trees);
    }
    if all.is_empty() {
        return Err(wrong("it has no <ensemble>"));
    }
    Ok(all)
}

/// The weight in the tag of a tree.
fn weight(tag: &str) -> Result<f32, Refusal> {
    let value = tag.split_once("weight=").map(|(_, rest)| rest);
    let quoted = value.and_then(|rest| rest.split(['"', '\'']).nth(1));
    number(quoted.ok_or_else(|| wrong("a <tree> has no weight"))?)
}

struct Tags<'a> {
    rest: &'a str,
    size: usize,
}

impl<'a> Tags<'a> {
    /// What is in the next `<…>`.
    fn tag(&mut self) -> Result<&'a str, Refusal> {
        let tag = self.rest.trim_start().strip_prefix('<');
        let (tag, rest) = tag
            .and_then(|rest| rest.split_once('>'))
            .ok_or_else(|| wrong("a tag is missing"))?;
        self.rest = rest;
        Ok(tag.trim())
    }

    fn next_is(&self, name: &str) -> bool {
        let tag = self.rest.trim_start().strip_prefix('<');
        let rest = tag.and_then(|tag| tag.strip_prefix(name));
        rest.is_some_and(|rest| rest.starts_with(|next: char| next == '>' || next.is_whitespace()))
    }

    fn expect(&mut self, name: &str) -> Result<(), Refusal> {
        let tag = self.tag()?;
        if tag.split_whitespace().next() == Some(name) {
            return Ok(());
        }
        Err(wrong(&format!("<{tag}> is where <{name}> has to be")))
    }

    /// The text in `<name>…</name>`.
    fn text(&mut self, name: &str) -> Result<&'a str, Refusal> {
        self.expect(name)?;
        let end = self.rest.find('<').unwrap_or(self.rest.len());
        let (text, rest) = self.rest.split_at(end);
        self.rest = rest;
        self.expect(&format!("/{name}"))?;
        Ok(text)
    }

    /// Reads a `<split>`, no more than `depth` deep, and gives the place of its node.
    fn split(&mut self, trees: &mut Trees, depth: usize) -> Result<usize, Refusal> {
        if depth == 0 {
            return Err(wrong("a tree is too deep"));
        }
        self.expect("split")?;
        let node = if self.next_is("output") {
            Node::Leaf(number(self.text("output")?)?)
        } else {
            Node::Split(Split {
                feature: feature(self.text("feature")?, self.size)?,
                threshold: number(self.text("threshold")?)?,
                left: self.split(trees, depth - 1)?,
                right: self.split(trees, depth - 1)?,
                // A feature that is missing counts as 0.
                missing_left: false,
            })
        };
        self.expect("/split")?;
        Ok(trees.push(node))
    }
}
