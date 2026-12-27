//! `has_child`, `has_parent` and `parent_id` as a request gives them.

use num_traits::ToPrimitive;

use super::{ParentId, Related, Side};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
    search::{
        full_text::text,
        named,
        nested::{ScoreMode, inner_hits},
        query::{self, Query, boost, unsupported},
    },
};

/// The parameters that both queries have.
struct Shared {
    name: &'static str,
    relation: Option<String>,
    query: Option<Query>,
    score_mode: ScoreMode,
    ignore_unmapped: bool,
    inner_hits: Option<Box<inner_hits::InnerHits>>,
    named: Vec<named::Named>,
    boost: f32,
}

/// Parses `{"has_child": {"type": "answer", "query": {…}}}` with `score_mode`, `min_children`, `max_children`,
/// `ignore_unmapped`, `inner_hits` and `boost`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter, `illegal_argument_exception` for a missing `type` or `query`, an
/// unknown `score_mode` and limits that no count is in, and those of the inner query and of `inner_hits`.
pub fn has_child(body: &Node) -> Result<Query, IndexError> {
    let mut shared = Shared::of("has_child");
    let (mut least, mut most) = (1, i64::from(i32::MAX));
    for param in params("has_child", body)? {
        match param.name.as_str() {
            "type" if is_value(param) => shared.relation = Some(text(&param.value)),
            "score_mode" if is_value(param) => {
                shared.score_mode = ScoreMode::parse(&text(&param.value))?;
            }
            "min_children" if is_value(param) => least = whole(param)?,
            "max_children" if is_value(param) => most = whole(param)?,
            _ => shared.read(param)?,
        }
    }
    let refused = |why: &str| IndexError::illegal_argument(format!("[has_child] {why}"));
    let relation = shared
        .relation
        .take()
        .ok_or_else(|| refused("requires 'type' field"))?;
    let query = shared.inner()?;
    if least < 0 {
        return Err(refused("requires non-negative 'min_children' field"));
    }
    if most < 0 {
        return Err(refused("requires non-negative 'max_children' field"));
    }
    if most < least {
        return Err(refused("'max_children' is less than 'min_children'"));
    }
    let [least, most] = [least, most].map(|count| count.to_u32().unwrap_or(u32::MAX));
    Ok(shared.done(Side::Children { least, most }, relation, query))
}

/// Parses `{"has_parent": {"parent_type": "question", "query": {…}}}` with `score`, `ignore_unmapped`, `inner_hits` and
/// `boost`.
///
/// # Errors
///
/// As [`has_child`].
pub fn has_parent(body: &Node) -> Result<Query, IndexError> {
    let mut shared = Shared::of("has_parent");
    for param in params("has_parent", body)? {
        match param.name.as_str() {
            "parent_type" if is_value(param) => shared.relation = Some(text(&param.value)),
            "score" if is_value(param) => {
                shared.score_mode = if flag(param)? {
                    ScoreMode::Max
                } else {
                    ScoreMode::None
                };
            }
            _ => shared.read(param)?,
        }
    }
    let relation = shared
        .relation
        .take()
        .ok_or_else(|| IndexError::illegal_argument("[has_parent] requires 'parent_type' field"))?;
    let query = shared.inner()?;
    Ok(shared.done(Side::Parent, relation, query))
}

/// Parses `{"parent_id": {"type": "answer", "id": "1"}}` with `ignore_unmapped` and `boost`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter, and Edgewit's `illegal_argument_exception` for a missing `id`,
/// for which OpenSearch fails.
pub fn parent_id(body: &Node) -> Result<Query, IndexError> {
    let (mut relation, mut id) = (None, None);
    let (mut ignore_unmapped, mut weight) = (false, 1.0);
    for param in params("parent_id", body)? {
        match param.name.as_str() {
            _ if param.value.kind == Kind::Null => {}
            "type" if is_value(param) => relation = Some(text(&param.value)),
            "id" if is_value(param) => id = Some(text(&param.value)),
            "ignore_unmapped" if is_value(param) => ignore_unmapped = flag(param)?,
            "boost" => weight = boost("parent_id", &param.value)?,
            "_name" => {}
            _ => return Err(unsupported("parent_id", param)),
        }
    }
    let id = id.ok_or_else(|| IndexError::illegal_argument("[parent_id] requires 'id' field"))?;
    Ok(Query::ParentId(ParentId {
        relation,
        id,
        ignore_unmapped,
        boost: weight,
    }))
}

impl Shared {
    fn of(name: &'static str) -> Self {
        Self {
            name,
            relation: None,
            query: None,
            score_mode: ScoreMode::None,
            ignore_unmapped: false,
            inner_hits: None,
            named: Vec::new(),
            boost: 1.0,
        }
    }

    fn read(&mut self, param: &Field) -> Result<(), IndexError> {
        match param.name.as_str() {
            _ if query::is_nothing(&param.value) => {}
            "query" if param.value.fields().is_some() => {
                let (query, found) = named::collecting(|| query::parse(&param.value));
                self.query = Some(query?);
                named::share(&found);
                self.named = found;
            }
            "inner_hits" if param.value.fields().is_some() => {
                self.inner_hits = Some(Box::new(inner_hits::parse(&param.value)?));
            }
            "ignore_unmapped" if is_value(param) => self.ignore_unmapped = flag(param)?,
            "boost" if is_value(param) => self.boost = boost(self.name, &param.value)?,
            "_name" if is_value(param) => {}
            "query" => {
                return Err(query::unsupported_at(
                    self.name,
                    param,
                    query::one_further(&param.value),
                ));
            }
            _ => return Err(unsupported(self.name, param)),
        }
        Ok(())
    }

    fn inner(&mut self) -> Result<Query, IndexError> {
        let name = self.name;
        self.query
            .take()
            .ok_or_else(|| IndexError::illegal_argument(format!("[{name}] requires 'query' field")))
    }

    fn done(self, side: Side, relation: String, query: Query) -> Query {
        let mut inner_hits = self.inner_hits;
        if let Some(inner_hits) = &mut inner_hits {
            inner_hits.name_queries(self.named);
        }
        Query::Related(Related {
            side,
            relation,
            query: Box::new(query),
            score_mode: self.score_mode,
            ignore_unmapped: self.ignore_unmapped,
            inner_hits,
            boost: self.boost,
        })
    }
}

fn params<'a>(name: &str, body: &'a Node) -> Result<&'a [Field], IndexError> {
    body.fields().ok_or_else(|| {
        IndexError::parsing(
            format!("[{name}] query malformed, no start_object after query name"),
            body.pos,
        )
    })
}

fn is_value(param: &Field) -> bool {
    !matches!(
        param.value.kind,
        Kind::Null | Kind::Object(_) | Kind::Array(_)
    )
}

fn flag(param: &Field) -> Result<bool, IndexError> {
    let given = text(&param.value);
    given.parse().map_err(|_| {
        IndexError::illegal_argument(format!(
            "Failed to parse value [{given}] as only [true] or [false] are allowed."
        ))
    })
}

/// A whole number, as Java's `intValue` reads one.
fn whole(param: &Field) -> Result<i64, IndexError> {
    let given = text(&param.value);
    let number = given.parse::<f64>().ok().and_then(|number| number.to_i32());
    number
        .map(i64::from)
        .ok_or_else(|| IndexError::number_format(&given))
}
