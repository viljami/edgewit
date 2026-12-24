//! A lone `*`, and `_exists_`: the documents that have a field.

use super::{ast::Node, expand::Expander};
use crate::{mapping::FieldType, search::query::Query};

impl Expander<'_> {
    /// `field:*` and `_exists_:field`: the documents that have the field a clause names, or the one its group or
    /// `default_field` does. Every document has `*`.
    pub(super) fn exists(&self, node: &Node, inherited: Option<&str>) -> Option<Query> {
        const EXISTS: &str = "_exists_";
        let (name, boost) = match node {
            Node::Exists { field, boost } => {
                let default = match &self.query.fields[..] {
                    [] => Some("*"),
                    [(name, _)] if !self.query.listed => Some(name.as_str()),
                    _ => None,
                };
                (field.as_deref().or(inherited).or(default)?, boost)
            }
            Node::Term { field, text, boost }
            | Node::Phrase {
                field, text, boost, ..
            } if field.as_deref().or(inherited) == Some(EXISTS) => (text.as_str(), boost),
            _ => return None,
        };
        let boost = boost.unwrap_or(1.0);
        Some(if name == "*" && matches!(node, Node::Exists { .. }) {
            Query::MatchAll { boost }
        } else {
            Query::Exists {
                field: name.to_owned(),
                boost,
            }
        })
    }

    /// `*` on the listed fields: the documents that have one, scored as a word that each field has.
    pub(super) fn any(&self, boost: f32) -> Query {
        let searched =
            |field: &FieldType| !matches!(field, FieldType::GeoPoint | FieldType::GeoShape(_));
        let fields = self.weighted(None, searched).into_iter();
        self.best_of(
            fields
                .map(|(field, weight)| Query::Exists {
                    field,
                    boost: boost * weight,
                })
                .collect(),
        )
    }
}
