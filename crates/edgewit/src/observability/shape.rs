//! What the objects look like. As in OpenSearch, an object keeps the parts that its type has, and drops the others.

use edgewit_core::{
    error::IndexError,
    json_tree::{self, Kind, Node},
    search::given::{self, text},
};
use serde_json::{Map, Value, json};

/// The parts of a value, and whether it needs them all.
#[derive(Debug)]
struct Shape {
    parts: &'static [(&'static str, Part)],
    is_whole: bool,
}

#[derive(Debug)]
enum Part {
    Text,
    Whole,
    Texts,
    One(&'static Shape),
    List(&'static Shape),
    /// The labels of a chart, which OpenSearch 3.10.1 refuses in every form.
    Labels,
}

/// The value that needs all of `parts`.
const fn whole(parts: &'static [(&'static str, Part)]) -> Shape {
    Shape {
        parts,
        is_whole: true,
    }
}

const fn any(parts: &'static [(&'static str, Part)]) -> Shape {
    Shape {
        parts,
        is_whole: false,
    }
}

const RANGE: Shape = whole(&[
    ("start", Part::Text),
    ("end", Part::Text),
    ("text", Part::Text),
]);
const TOKEN: Shape = whole(&[("name", Part::Text), ("type", Part::Text)]);
const FIELDS: Shape = whole(&[("text", Part::Text), ("tokens", Part::List(&TOKEN))]);

const QUERY: Shape = any(&[
    ("name", Part::Text),
    ("description", Part::Text),
    ("query", Part::Text),
    ("selected_date_range", Part::One(&RANGE)),
    ("selected_timestamp", Part::One(&TOKEN)),
    ("selected_fields", Part::One(&FIELDS)),
]);

const VISUALIZATION: Shape = any(&[
    ("name", Part::Text),
    ("description", Part::Text),
    ("query", Part::Text),
    ("type", Part::Text),
    ("selected_date_range", Part::One(&RANGE)),
    ("selected_timestamp", Part::One(&TOKEN)),
    ("selected_fields", Part::One(&FIELDS)),
    ("application_id", Part::Text),
    ("user_configs", Part::Text),
    ("sub_type", Part::Text),
    ("metric_type", Part::Text),
    ("units_of_measure", Part::Text),
    ("selected_labels", Part::Labels),
]);

const PLACED: Shape = whole(&[
    ("id", Part::Text),
    ("savedVisualizationId", Part::Text),
    ("x", Part::Whole),
    ("y", Part::Whole),
    ("w", Part::Whole),
    ("h", Part::Whole),
]);
const TIMES: Shape = whole(&[("to", Part::Text), ("from", Part::Text)]);
const FILTER: Shape = whole(&[("query", Part::Text), ("language", Part::Text)]);

const PANEL: Shape = any(&[
    ("name", Part::Text),
    ("visualizations", Part::List(&PLACED)),
    ("timeRange", Part::One(&TIMES)),
    ("queryFilter", Part::One(&FILTER)),
    ("applicationId", Part::Text),
]);

const APPLICATION: Shape = any(&[
    ("name", Part::Text),
    ("description", Part::Text),
    ("baseQuery", Part::Text),
    ("servicesEntities", Part::Texts),
    ("traceGroups", Part::Texts),
    ("panelId", Part::Text),
    ("availabilityVisId", Part::Text),
]);

const TIMESTAMP: Shape = any(&[
    ("name", Part::Text),
    ("index", Part::Text),
    ("type", Part::Text),
    ("dsl_type", Part::Text),
]);

const OUTPUT: Shape = whole(&[
    ("result", Part::Text),
    ("outputType", Part::Text),
    ("execution_time", Part::Text),
]);
const INPUT: Shape = whole(&[("inputText", Part::Text), ("inputType", Part::Text)]);
const PARAGRAPH: Shape = whole(&[
    ("output", Part::List(&OUTPUT)),
    ("input", Part::One(&INPUT)),
    ("dateCreated", Part::Text),
    ("dateModified", Part::Text),
    ("id", Part::Text),
]);

const NOTEBOOK: Shape = any(&[
    ("name", Part::Text),
    ("dateCreated", Part::Text),
    ("dateModified", Part::Text),
    ("backend", Part::Text),
    ("paragraphs", Part::List(&PARAGRAPH)),
]);

/// The types of objects, by the names that their contents have in a body and a document.
const TYPES: [(&str, &Shape); 6] = [
    ("notebook", &NOTEBOOK),
    ("savedQuery", &QUERY),
    ("savedVisualization", &VISUALIZATION),
    ("operationalPanel", &PANEL),
    ("application", &APPLICATION),
    ("timestamp", &TIMESTAMP),
];

/// The names of the types, in the order that sorts by a name follow.
pub(super) fn types() -> impl Iterator<Item = &'static str> {
    TYPES.into_iter().map(|(name, _)| name)
}

/// The type that the document `kept` has.
pub(super) fn type_of(kept: &Value) -> Option<&'static str> {
    types().find(|name| kept.get(name).is_some())
}

/// What somebody writes.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Given {
    pub id: Option<String>,
    pub kind: &'static str,
    pub content: Value,
}

impl Given {
    /// Reads `body`. An `objectId` in it goes before the `id` of the path.
    pub fn parse(body: &[u8], mut id: Option<String>) -> Result<Self, IndexError> {
        if body.trim_ascii().is_empty() {
            return Err(IndexError::parse("request body is required"));
        }
        let body = String::from_utf8_lossy(body);
        let body = json_tree::parse(&body).map_err(IndexError::parse)?;
        let fields = body.fields();
        let fields = fields.ok_or_else(|| given::misplaced("START_OBJECT", &body))?;
        let mut object = None;
        for field in fields {
            if field.name == "objectId" {
                id = Some(text(&field.value)?);
            } else if object.is_none()
                && let Some((kind, shape)) = TYPES.into_iter().find(|(kind, _)| *kind == field.name)
            {
                object = Some((kind, shape.read(&field.value)?));
            }
        }
        let (kind, content) = object.ok_or_else(|| absent("Object type"))?;
        Ok(Self { id, kind, content })
    }
}

fn absent(name: &str) -> IndexError {
    IndexError::illegal_argument(format!("{name} field absent"))
}

impl Shape {
    fn read(&self, node: &Node) -> Result<Value, IndexError> {
        let fields = node
            .fields()
            .ok_or_else(|| given::misplaced("START_OBJECT", node))?;
        let mut kept = Map::new();
        for field in fields {
            let part = self.parts.iter().find(|(name, _)| *name == field.name);
            if let Some((name, part)) = part {
                kept.insert((*name).to_owned(), part.read(&field.value)?);
            }
        }
        let mut names = self.parts.iter().map(|(name, _)| *name);
        match names.find(|name| self.is_whole && !kept.contains_key(*name)) {
            Some(name) => Err(absent(name)),
            None => Ok(Value::Object(kept)),
        }
    }
}

impl Part {
    fn read(&self, node: &Node) -> Result<Value, IndexError> {
        match self {
            Self::Text => text(node).map(Value::String),
            Self::Whole => given::int(node).map(|number| json!(number)),
            Self::Texts => each(node, |item| text(item).map(Value::String)),
            Self::One(shape) => shape.read(node),
            Self::List(shape) => each(node, |item| shape.read(item)),
            Self::Labels => each(node, |_| Ok(Value::Null)).and(Err(absent("labels"))),
        }
    }
}

/// The items of a list, each read by `read`.
fn each(
    node: &Node,
    read: impl Fn(&Node) -> Result<Value, IndexError>,
) -> Result<Value, IndexError> {
    let Kind::Array(items) = &node.kind else {
        return Err(given::misplaced("START_ARRAY", node));
    };
    items.iter().map(read).collect()
}

#[cfg(test)]
mod tests;
