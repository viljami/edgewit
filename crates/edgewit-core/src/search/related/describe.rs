//! `has_child`, `has_parent` and `parent_id` as Lucene writes them.

use super::{ParentId, Related};
use crate::{
    mapping::Mappings,
    search::describe::{boosted, java_float},
};

const NONE: &str = "MatchNoDocsQuery(\"\")";

#[must_use]
pub fn related(mappings: &Mappings, query: &Related) -> String {
    let join = mappings.join();
    let ids = join.and_then(|join| Some(join.ids(query.parent(&join)?)));
    ids.map_or_else(
        || NONE.to_owned(),
        |ids| boosted(format!("LateParsingQuery {{joinField={ids}}}"), query.boost),
    )
}

#[must_use]
pub fn children(mappings: &Mappings, query: &ParentId) -> String {
    let join = mappings.join();
    let shown = join.and_then(|join| {
        let relation = query.relation.as_deref()?;
        let ids = join.ids(join.parent_of(relation)?);
        let shown = format!("+{ids}:{} #{}:{relation}", query.id, join.field);
        Some(if (query.boost - 1.0).abs() < f32::EPSILON {
            shown
        } else {
            format!("({shown})^{}", java_float(query.boost))
        })
    });
    shown.unwrap_or_else(|| NONE.to_owned())
}
