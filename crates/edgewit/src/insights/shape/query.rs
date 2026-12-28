//! The shape of a query: its name, and below it those of its clauses.

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Map, Value};

use super::{Fields, named};

/// What stands beside the name of the field in the queries that have it as a key.
const OPTIONS: [&str; 13] = [
    "_name",
    "boost",
    "distance",
    "distance_type",
    "filter_type",
    "ignore_malformed",
    "ignore_unmapped",
    "optimize_bbox",
    "type",
    "unit",
    "use_field_mask",
    "validation_method",
    "value_type",
];

/// The queries that have the name of a field as a key.
const KEYED: [&str; 21] = [
    "fuzzy",
    "geo_bounding_box",
    "geo_distance",
    "geo_polygon",
    "geo_shape",
    "knn",
    "match",
    "match_bool_prefix",
    "match_phrase",
    "match_phrase_prefix",
    "neural",
    "neural_sparse",
    "prefix",
    "range",
    "regexp",
    "span_gap",
    "span_term",
    "term",
    "terms",
    "wildcard",
    "xy_shape",
];

/// Those that have it as the value of `field`.
const VALUED: [&str; 3] = ["distance_feature", "exists", "field_masking_span"];

/// Those whose clauses a shape names without what is below them, as it does for every query of spans.
const SHALLOW: [&str; 2] = ["boosting", "script_score"];

/// How the clauses of a query count, in the order that a shape has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Occur {
    Must,
    Filter,
    Should,
    MustNot,
}

impl Occur {
    const fn name(self) -> &'static str {
        match self {
            Self::Must => "must",
            Self::Filter => "filter",
            Self::Should => "should",
            Self::MustNot => "must_not",
        }
    }
}

/// A query of a shape.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Part {
    name: String,
    field: Option<String>,
    /// Without groups that have none.
    clauses: Vec<(Occur, Vec<Part>)>,
}

impl Part {
    fn plain(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            field: None,
            clauses: Vec::new(),
        }
    }

    fn matches_none(&self) -> bool {
        self.name == "match_none"
    }

    /// Reads `query` as OpenSearch has it once it is rewritten; `None` for what is no query.
    pub(super) fn read(query: &Value) -> Option<Self> {
        let (name, body) = query.as_object()?.iter().next()?;
        let empty = Map::new();
        let body = body.as_object().unwrap_or(&empty);
        if name == "wrapper" {
            let text = STANDARD.decode(body.get("query")?.as_str()?).ok()?;
            return Self::read(&serde_json::from_slice(&text).ok()?);
        }
        let field = if KEYED.contains(&name.as_str()) {
            named(body, &OPTIONS).map(|(field, _)| field.clone())
        } else if VALUED.contains(&name.as_str()) {
            body.get("field").and_then(Value::as_str).map(str::to_owned)
        } else {
            None
        };
        let clauses = clauses(name, body);
        let written = match name.as_str() {
            "field_masking_span" => "span_field_masking",
            name => name,
        };
        let part = Self {
            name: written.to_owned(),
            field,
            clauses,
        };
        Some(part.simplified())
    }

    /// A query that finds nothing, or everything, for sure is only that.
    fn simplified(self) -> Self {
        let of = |occur: Occur| {
            let found = self.clauses.iter().find(|(one, _)| *one == occur);
            found.map_or(&[][..], |(_, parts)| parts.as_slice())
        };
        let any_none = |occur: Occur| of(occur).iter().any(Self::matches_none);
        let finds_none = match self.name.as_str() {
            "bool" if self.clauses.is_empty() => return Self::plain("match_all"),
            "bool" => {
                let should = of(Occur::Should);
                any_none(Occur::Must)
                    || any_none(Occur::Filter)
                    || (of(Occur::Must).is_empty()
                        && of(Occur::Filter).is_empty()
                        && !should.is_empty()
                        && should.iter().all(Self::matches_none))
            }
            "boosting" | "function_score" | "script_score" => any_none(Occur::Must),
            "constant_score" => any_none(Occur::Filter),
            _ => false,
        };
        if finds_none {
            Self::plain("match_none")
        } else {
            self
        }
    }

    /// Adds this query to a shape, so many spaces in.
    pub(super) fn write(&self, indent: usize, fields: Fields<'_>, out: &mut String) {
        self.write_name(indent, fields, out);
        let is_shallow = self.name.starts_with("span_") || SHALLOW.contains(&self.name.as_str());
        for (occur, parts) in &self.clauses {
            out.extend(std::iter::repeat_n(' ', indent + 2));
            out.push_str(occur.name());
            out.push_str(":\n");
            for part in parts {
                if is_shallow {
                    part.write_name(indent + 4, fields, out);
                } else {
                    part.write(indent + 4, fields, out);
                }
            }
        }
    }

    fn write_name(&self, indent: usize, fields: Fields<'_>, out: &mut String) {
        out.extend(std::iter::repeat_n(' ', indent));
        out.push_str(&self.name);
        fields.write(self.field.as_deref(), out);
        out.push('\n');
    }
}

/// The clauses of the query `name`. OpenSearch goes into these only.
fn clauses(name: &str, body: &Map<String, Value>) -> Vec<(Occur, Vec<Part>)> {
    let keys: &[(Occur, &str)] = match name {
        "bool" => &[
            (Occur::Must, "must"),
            (Occur::Filter, "filter"),
            (Occur::Should, "should"),
            (Occur::MustNot, "must_not"),
        ],
        "boosting" => &[(Occur::Must, "positive"), (Occur::Should, "negative")],
        "constant_score" => &[(Occur::Filter, "filter")],
        "dis_max" => &[(Occur::Should, "queries")],
        "field_masking_span" | "function_score" | "has_child" | "has_parent" | "nested"
        | "script_score" => &[(Occur::Must, "query")],
        "knn" | "neural" => return within_field(body),
        "span_containing" | "span_within" => &[(Occur::Must, "big"), (Occur::Must, "little")],
        "span_first" | "span_multi" => &[(Occur::Must, "match")],
        "span_near" => &[(Occur::Must, "clauses")],
        "hybrid" => &[(Occur::Must, "queries")],
        "span_not" => &[(Occur::Must, "include"), (Occur::MustNot, "exclude")],
        "span_or" => &[(Occur::Should, "clauses")],
        _ => &[],
    };
    let mut found: Vec<(Occur, Vec<Part>)> = keys
        .iter()
        .map(|(occur, key)| (*occur, parts(body.get(*key))))
        .filter(|(_, parts)| !parts.is_empty())
        .collect();
    if name == "function_score" && found.is_empty() {
        found.push((Occur::Must, vec![Part::plain("match_all")]));
    }
    found
}

/// The `filter` of a search by a vector, which stands below the field.
fn within_field(body: &Map<String, Value>) -> Vec<(Occur, Vec<Part>)> {
    let options = named(body, &OPTIONS).map(|(_, options)| options);
    let filter = parts(options.and_then(|options| options.get("filter")));
    if filter.is_empty() {
        return Vec::new();
    }
    vec![(Occur::Filter, filter)]
}

/// One query or a list of them.
fn parts(given: Option<&Value>) -> Vec<Part> {
    match given {
        None => Vec::new(),
        Some(Value::Array(queries)) => queries.iter().filter_map(Part::read).collect(),
        Some(query) => Part::read(query).into_iter().collect(),
    }
}
