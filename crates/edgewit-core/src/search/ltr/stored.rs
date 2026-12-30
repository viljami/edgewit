//! `sltr`: a model or a set of features that a feature store has. The server reads it before the search runs, and puts it
//! into the query.

use std::sync::Arc;

use edgewit_ltr::{
    element::Element,
    feature::{Feature as Stored, SCRIPT},
    model,
    ranker::Ranker,
    set::{self, FeatureSet},
};
use serde_json::Value;

use super::{
    Ltr, error,
    ranked::{Feature, Of, Operand, Ranked},
    script::{self, Script},
    text, texts, unfit, unknown,
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{self, Kind, Node},
    mustache::{Escape, Limits, Template},
    search::{
        query::{self, object},
        shape_query::indexed,
    },
};

pub const NAME: &str = "sltr";

/// The store of those that name none.
pub const DEFAULT_STORE: &str = ".ltrstore";

/// The index of the store `name`.
#[must_use]
pub fn index(name: Option<&str>) -> String {
    name.map_or_else(
        || DEFAULT_STORE.to_owned(),
        |name| format!("{DEFAULT_STORE}_{name}"),
    )
}

/// What a query asks its store for: the type of the element, and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// The index of the store.
    pub index: String,
    pub kind: &'static str,
    pub name: String,
}

impl Wanted {
    /// The error when the store does not have it.
    #[must_use]
    pub fn unknown(&self) -> IndexError {
        let reason = format!("Unknown {} [{}]", self.kind, self.name);
        IndexError::of(ErrorKind::ResourceNotFoundException, reason)
    }
}

/// A query as it is given.
struct Asked<'a> {
    wanted: Wanted,
    params: Value,
    active: Vec<String>,
    boost: f32,
    /// What the server put there.
    found: Option<&'a Node>,
    refused: Option<&'a Node>,
}

/// What the query `body` wants; `None` for one that is wrong.
#[must_use]
pub fn wanted(body: &Node) -> Option<Wanted> {
    read(body).ok().map(|asked| asked.wanted)
}

fn read(body: &Node) -> Result<Asked<'_>, IndexError> {
    let (mut model, mut set, mut store, mut params) = (None, None, None, None);
    let (mut active, mut boost, mut found, mut refused) = (Vec::new(), 1.0, None, None);
    for field in object(NAME, body)? {
        match (field.name.as_str(), &field.value.kind) {
            ("model", _) => model = Some(text(NAME, field)?),
            ("featureset", _) => set = Some(text(NAME, field)?),
            ("store", _) => store = Some(text(NAME, field)?),
            ("params", Kind::Object(_)) => params = Some(field.value.to_value()),
            ("active_features", _) => active = texts(NAME, field)?,
            // The scores of the features are never calculated twice for a shard.
            ("cache", Kind::Bool(_)) | ("_name", _) => {}
            ("cache" | "params", _) => return Err(unfit(NAME, field)),
            ("boost", _) => boost = query::boost(NAME, &field.value)?,
            (indexed::FOUND, _) => found = Some(&field.value),
            (indexed::REFUSED, _) => refused = Some(&field.value),
            _ => return Err(unknown(NAME, field)),
        }
    }
    let refuse = |why: &str| Err(IndexError::parsing(why, body.end));
    let (kind, name) = match (model, set) {
        (Some(model), _) => (model::TYPE, model),
        (None, Some(set)) => (set::TYPE, set),
        (None, None) => return refuse("Either [model] or [featureset] must be set."),
    };
    let Some(params) = params else {
        return refuse("Field [params] is mandatory.");
    };
    Ok(Asked {
        wanted: Wanted {
            index: index(store.as_deref()),
            kind,
            name,
        },
        params,
        active,
        boost,
        found,
        refused,
    })
}

/// Parses `{"model": "m", "params": {"keywords": "rambo"}}` with what the server found.
pub(super) fn parse(body: &Node) -> Result<Ltr, IndexError> {
    let asked = read(body)?;
    if let Some(refused) = asked.refused {
        return Ok(Ltr::Refused(indexed::refusal(&refused.to_value())));
    }
    let Some(found) = asked.found else {
        return Err(indexed::unread("[sltr]"));
    };
    let ranked = ranked(&asked, &found.to_value());
    Ok(ranked.map_or_else(Ltr::Refused, Ltr::Ranked))
}

/// Checks an `element` that is to be kept.
///
/// # Errors
///
/// What is wrong with the first of its features that cannot be used.
pub fn check(element: &Element) -> Result<(), IndexError> {
    element.check().map_err(error)?;
    let features = match element {
        Element::Feature(feature) => std::slice::from_ref(feature),
        Element::Set(set) => &set.features,
        Element::Model(model) => &model.set.features,
    };
    let mut scripts = features.iter().filter(|feature| feature.language == SCRIPT);
    scripts.try_for_each(|feature| script::read(feature).map(|_| ()))
}

/// The features and the ranker of `source`, a document of a store, for what the query asks.
fn ranked(asked: &Asked<'_>, source: &Value) -> Result<Ranked, IndexError> {
    let element = Element::stored(source, asked.wanted.kind).map_err(error)?;
    let (set, ranker) = match element {
        Element::Model(model) => {
            let ranker = model.ranker().map_err(error)?;
            (model.set, ranker)
        }
        Element::Set(set) => {
            set.check().map_err(error)?;
            let ranker = Ranker::sum(set.features.len());
            (set, ranker)
        }
        Element::Feature(_) => return Err(asked.wanted.unknown()),
    };
    let places = set.places();
    if let Some(unknown) = asked
        .active
        .iter()
        .find(|name| !places.contains_key(name.as_str()))
    {
        let why = format!("Feature: [{unknown}] provided in active_features does not exist");
        return Err(IndexError::illegal_argument(why));
    }
    let features = set.features.iter().map(|feature| {
        let is_active = asked.active.is_empty() || asked.active.contains(&feature.name);
        let of = if is_active {
            made(feature, &set, &asked.params)?
        } else {
            Of::Inactive
        };
        Ok(Feature {
            name: Some(feature.name.clone()),
            of,
        })
    });
    Ok(Ranked {
        features: features.collect::<Result<_, IndexError>>()?,
        ranker: Arc::new(ranker),
        boost: asked.boost,
    })
}

/// What scores `feature` of `set` with `params`.
fn made(feature: &Stored, set: &FeatureSet, params: &Value) -> Result<Of, IndexError> {
    feature.check_params(params).map_err(error)?;
    if feature.language == SCRIPT {
        return Ok(Of::Script(Box::new(Script::new(feature, params)?)));
    }
    let Some(expression) = feature.expression().map_err(error)? else {
        let query = templated(feature, params).map_err(|cause| {
            let why = format!(
                "Cannot create query while parsing feature [{}]",
                feature.name
            );
            IndexError::of(ErrorKind::QueryShardException, why).with_caused_by(cause)
        })?;
        return Ok(Of::Query(Box::new(query)));
    };
    let places = set.places();
    let operands = expression.names().iter().map(|name| {
        if feature.params.contains(name) {
            let number = params.get(name).and_then(Value::as_f64);
            return number.map(Operand::Number).ok_or_else(|| {
                let why = format!("parameter: {name} expected to be of type Double");
                IndexError::illegal_argument(why)
            });
        }
        let place = places.get(name.as_str()).copied();
        place
            .map(Operand::Feature)
            .ok_or_else(|| IndexError::illegal_argument(format!("Unknown feature [{name}]")))
    });
    Ok(Of::Derived {
        operands: operands.collect::<Result<_, _>>()?,
        text: feature.text(),
        expression: Arc::new(expression),
    })
}

fn templated(feature: &Stored, params: &Value) -> Result<query::Query, IndexError> {
    let template = Template::parse(&feature.text(), Escape::Json)?;
    let text = template.render(params, Limits::SEARCH)?;
    let node = json_tree::parse(&text)
        .map_err(|why| IndexError::of(ErrorKind::JsonParseException, why))?;
    query::parse(&node)
}
