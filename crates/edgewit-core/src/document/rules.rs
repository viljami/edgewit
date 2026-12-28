//! What a document is checked against.

use super::Routed;
use crate::{
    catalog::IndexMeta,
    data_stream::Backing,
    mapping::Mappings,
    search::compile::{Context, Place},
};

/// What a document is checked against: an index's mappings, and how deep and how large one document may be.
#[derive(Debug, Clone, Copy)]
pub struct Rules<'a> {
    pub mappings: &'a Mappings,
    /// The mappings before the document's own new fields. An object they have may be deeper than `depth`: indices
    /// from before the limit existed keep taking the documents they took (ADR 0109).
    pub known: &'a Mappings,
    /// `index.mapping.depth.limit`: how deep a document's objects may nest, and its arrays.
    pub depth: u64,
    /// `index.mapping.nested_objects.limit`: how many objects its `nested` fields may hold in all.
    pub nested_objects: u64,
    /// The data stream the index is a backing index of (ADR 0130).
    pub data_stream: Option<&'a Backing>,
    pub routed: Routed<'a>,
    /// Whether no document is too much for `mappings` ([`super::spread::takes_all`]). False too when that is not known.
    pub takes_all: bool,
    /// The index, for the queries that a document saves.
    pub on: Place<'a>,
}

impl<'a> Rules<'a> {
    /// The rules of the index `meta`. A follower index takes every document its leader took.
    #[must_use]
    pub fn of(meta: &'a IndexMeta) -> Self {
        let limits = &meta.settings.limits;
        let own = |limit| match meta.settings.follower_of {
            Some(_) => u64::MAX,
            None => limit,
        };
        Self {
            mappings: &meta.mappings,
            known: &meta.mappings,
            depth: own(limits.depth()),
            nested_objects: own(limits.nested_objects()),
            data_stream: meta.data_stream.as_ref(),
            routed: Routed::By(None),
            takes_all: false,
            on: Place::of(meta),
        }
    }

    /// The rules of the index that `ctx` searches, for a document that a query brings.
    #[must_use]
    pub fn for_query(ctx: &Context<'a>) -> Self {
        let mappings = ctx.mappings.all_fields();
        Self {
            mappings,
            known: mappings,
            depth: ctx.limits.depth(),
            nested_objects: ctx.limits.nested_objects(),
            data_stream: None,
            routed: Routed::By(None),
            takes_all: false,
            on: ctx.place(),
        }
    }

    /// The same for a document with this `routing`.
    #[must_use]
    pub fn routed_by(self, routing: Option<&'a str>) -> Self {
        Self {
            routed: Routed::By(routing),
            ..self
        }
    }
}
