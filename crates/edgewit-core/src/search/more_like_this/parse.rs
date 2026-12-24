//! `more_like_this` as a request gives it.

use super::{Item, Likes, Limits, MoreLikeThis, items};
use crate::{
    error::IndexError,
    if_version::IfVersion,
    json_tree::{Field, Kind, Node},
    search::{
        params::{not_a_flag, number, text},
        query::{Bool, Query, boost, float, object, unsupported},
        shape_query::indexed::{FOUND, REFUSED, refusal},
    },
    term_vectors::request::analyzers,
};

const NAME: &str = "more_like_this";
/// Its name in errors about parameters.
const SHORT: &str = "mlt";

/// Parses `{"more_like_this": {"fields": ["title"], "like": ["some text", {"_id": "1"}], "min_term_freq": 1}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a parameter that it does not have and without `like`, its `parse_exception` for a
/// document that it cannot read, and its errors for values of the wrong kind.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let mut query = MoreLikeThis {
        fields: None,
        like: Likes::default(),
        unlike: Likes::default(),
        limits: Limits {
            words: 25,
            min_in_like: 2,
            min_documents: 5,
            max_documents: i32::MAX,
            min_length: 0,
            max_length: 0,
        },
        stop_words: Vec::new(),
        analyzer: None,
        minimum_should_match: "30%".to_owned(),
        boost_terms: 0.0,
        is_strict: true,
        boost: 1.0,
    };
    let (mut words, mut include) = (25, false);
    for param in object(NAME, body)? {
        let value = &param.value;
        // As in OpenSearch, it is as if the parameter was not there.
        if value.kind == Kind::Null {
            continue;
        }
        match (param.name.as_str(), &value.kind) {
            ("like", _) => likes(value, &mut query.like)?,
            ("unlike", _) => likes(value, &mut query.unlike)?,
            ("fields", Kind::Array(names)) => query.fields = Some(texts(names)?),
            ("stop_words", Kind::Array(words)) => query.stop_words = texts(words)?,
            (_, Kind::Array(_) | Kind::Object(_)) => return Err(unsupported(SHORT, param)),
            ("max_query_terms", _) => words = number(value)?,
            ("min_term_freq", _) => query.limits.min_in_like = number(value)?,
            ("min_doc_freq", _) => query.limits.min_documents = number(value)?,
            ("max_doc_freq", _) => query.limits.max_documents = number(value)?,
            ("min_word_length", _) => query.limits.min_length = number(value)?,
            ("max_word_length", _) => query.limits.max_length = number(value)?,
            ("analyzer", _) => query.analyzer = Some(text(value)?),
            ("minimum_should_match", _) => query.minimum_should_match = text(value)?,
            ("boost_terms", _) => query.boost_terms = float(SHORT, param)?,
            ("include", _) => include = flag(param)?,
            ("fail_on_unsupported_field", _) => query.is_strict = flag(param)?,
            ("boost", _) => query.boost = boost(NAME, value)?,
            ("_name", _) => {}
            _ => return Err(unsupported(SHORT, param)),
        }
    }
    let missing = |what: &str| IndexError::parsing(format!("{NAME} requires {what}"), body.end);
    if query.like == Likes::default() {
        return Err(missing("'like' to be specified"));
    }
    if query.fields.as_ref().is_some_and(Vec::is_empty) {
        return Err(missing("'fields' to be non-empty"));
    }
    query.limits.words = usize::try_from(words)
        .ok()
        .filter(|&words| words > 0)
        .ok_or_else(|| {
            IndexError::illegal_argument("requires 'maxQueryTerms' to be greater than 0")
        })?;
    Ok(beside_itself(query, include))
}

/// `query`, and unless it is to `include` them, without the documents in it.
fn beside_itself(mut query: MoreLikeThis, include: bool) -> Query {
    if query.like.items.is_empty() {
        return Query::MoreLikeThis(Box::new(query));
    }
    let ids = query.like.items.iter().filter_map(|item| item.id.clone());
    let ids: Vec<String> = ids.filter(|_| !include).collect();
    let boost = std::mem::replace(&mut query.boost, 1.0);
    let must_not = (!ids.is_empty()).then_some(Query::Ids {
        values: ids,
        boost: 1.0,
    });
    Query::Bool(Bool {
        should: vec![Query::MoreLikeThis(Box::new(query))],
        must_not: must_not.into_iter().collect(),
        boost,
        ..Bool::default()
    })
}

fn texts(nodes: &[Node]) -> Result<Vec<String>, IndexError> {
    nodes.iter().map(text).collect()
}

fn flag(param: &Field) -> Result<bool, IndexError> {
    let given = text(&param.value)?;
    match given.as_str() {
        "true" => Ok(true),
        "false" | "" => Ok(false),
        other => Err(not_a_flag(other)),
    }
}

fn likes(node: &Node, likes: &mut Likes) -> Result<(), IndexError> {
    for like in listed(node) {
        match &like.kind {
            Kind::Null | Kind::Array(_) => {
                let why = "Content of 'like' parameter should either be a string or an object";
                return Err(IndexError::illegal_argument(why));
            }
            Kind::Object(_) => likes.items.push(item(like)?),
            _ => likes.texts.push(like.as_text()),
        }
    }
    Ok(())
}

/// The values of a `like` or an `unlike`.
#[must_use]
pub fn listed(node: &Node) -> &[Node] {
    match &node.kind {
        Kind::Array(nodes) => nodes,
        _ => std::slice::from_ref(node),
    }
}

/// A document.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for a parameter that it does not have, and for both or none of `_id` and `doc`.
pub fn item(node: &Node) -> Result<Item, IndexError> {
    let refused =
        |why: &str| IndexError::parse(format!("failed to parse More Like This item. {why}"));
    let mut item = Item::default();
    for param in node.fields().unwrap_or_default() {
        let value = &param.value;
        match param.name.as_str() {
            "_index" => item.index = Some(text(value)?),
            "_id" => item.id = Some(text(value)?),
            "doc" => {
                item.document = Some(value.to_value().as_object().cloned().unwrap_or_default());
            }
            "fields" => match &value.kind {
                Kind::Array(names) => item.fields = Some(texts(names)?).filter(|it| !it.is_empty()),
                _ => return Err(refused("field [fields] must be an array")),
            },
            "per_field_analyzer" => item.analyzers = analyzers(value)?,
            "routing" => item.routing = Some(text(value)?),
            "version" => {
                // The parser of a `long` fails with another type than that of an `int`.
                let failed = |why: IndexError| IndexError::illegal_argument(why.reason);
                item.version = Some(number(value).map_err(failed)?);
            }
            "version_type" => {
                let name = text(value)?;
                IfVersion::default().set_type(&name)?;
                item.version_type = Some(name);
            }
            FOUND => item.found = Some(Ok(items::read(&value.to_value())?)),
            REFUSED => item.found = Some(Err(refusal(&value.to_value()).reason)),
            name => return Err(refused(&format!("unknown field [{name}]"))),
        }
    }
    match (&item.id, &item.document) {
        (Some(_), Some(_)) => Err(refused(
            "either [id] or [doc] can be specified, but not both!",
        )),
        (None, None) => Err(refused("neither [id] nor [doc] is specified!")),
        _ => Ok(item),
    }
}
