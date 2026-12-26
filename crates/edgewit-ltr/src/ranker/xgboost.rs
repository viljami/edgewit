//! Models of `XGBoost`: what `get_dump(dump_format="json")` gives, and what `save_model("….json")` writes.

use std::collections::HashMap;

use num_traits::AsPrimitive;
use serde_json::Value;

use super::{
    Kind,
    trees::{Left, Node, Split, Trees},
};
use crate::{Refusal, fields::Fields};

type Places<'a> = HashMap<&'a str, usize>;

/// The fields of a node of a dumped tree.
const NODE: [&str; 9] = [
    "nodeid",
    "depth",
    "split",
    "split_condition",
    "no",
    "yes",
    "missing",
    "leaf",
    "children",
];

/// Whether a model with the `objective` ends in a sigmoid.
fn is_logistic(objective: &str) -> Result<bool, Refusal> {
    match objective {
        "binary:logitraw" | "rank:ndcg" | "rank:map" | "rank:pairwise" | "reg:linear" => Ok(false),
        "binary:logistic" | "reg:logistic" => Ok(true),
        _ => Err(Refusal::bad(format!(
            "Objective [{objective}] is not a valid XGBoost objective"
        ))),
    }
}

/// Reads trees that name their features: a list of them, or an object with `objective` and `splits`.
pub(super) fn dumped(places: &Places, definition: &Value) -> Result<Kind, Refusal> {
    let mut logistic = false;
    let mut missing_as_zero = false;
    let splits = match definition {
        Value::Array(splits) => splits.as_slice(),
        Value::Object(_) => {
            let known = ["objective", "splits", "missing_as_zero"];
            let fields = Fields::of("xgboost_definition", definition, &known)?;
            if let Some(objective) = fields.text("objective")? {
                logistic = is_logistic(&objective)?;
            }
            missing_as_zero = fields.boolean("missing_as_zero")?.unwrap_or_default();
            fields
                .values("splits")?
                .ok_or_else(|| Refusal::parsing("XGBoost model missing required field [splits]"))?
        }
        _ => {
            return Err(Refusal::parsing(
                "Expected [START_ARRAY] or [START_OBJECT] for an XGBoost model",
            ));
        }
    };
    if splits.is_empty() {
        return Err(Refusal::parsing(
            "XGBoost model must define at lease one tree",
        ));
    }
    let mut trees = Trees::new(Left::Below);
    for tree in splits {
        let root = node(places, tree, &mut trees)?;
        trees.plant(root, 1.0);
    }
    Ok(Kind::XgBoost {
        trees,
        is_logistic: logistic,
        missing_as_zero,
    })
}

/// Adds the node `body` and those below it. The place of the node.
///
/// The JSON parser limits how deep they are.
fn node(places: &Places, body: &Value, trees: &mut Trees) -> Result<usize, Refusal> {
    let fields = Fields::of("node", body, &NODE)?;
    let id = fields.whole("nodeid")?;
    if let Some(leaf) = fields.number("leaf")? {
        if id.is_none() {
            return Err(Refusal::parsing(
                "This leaf does not have all the required fields",
            ));
        }
        return Ok(trees.push(Node::Leaf(leaf)));
    }
    let incomplete = || Refusal::parsing("This split does not have all the required fields");
    let (Some(name), Some(threshold), Some(yes), Some(no), Some(_), Some(_), Some([left, right])) = (
        fields.text("split")?,
        fields.number("split_condition")?,
        fields.whole("yes")?,
        fields.whole("no")?,
        fields.whole("depth")?,
        id,
        fields.values("children")?,
    ) else {
        return Err(incomplete());
    };
    let missing = fields.whole("missing")?;
    let is_child = |id: i64, child: &Value| child["nodeid"].as_i64() == Some(id);
    if !is_child(yes, left)
        || !is_child(no, right)
        || missing.is_some_and(|id| id != yes && id != no)
    {
        return Err(Refusal::parsing(
            "Split structure is invalid, yes, no and/or missing branches does not point to the proper children.",
        ));
    }
    let feature = *places
        .get(name.as_str())
        .ok_or_else(|| Refusal::parsing(format!("Unknown feature [{name}]")))?;
    let split = Split {
        feature,
        threshold,
        left: node(places, left, trees)?,
        right: node(places, right, trees)?,
        missing_left: missing == Some(yes),
    };
    Ok(trees.push(Node::Split(split)))
}

fn missing(name: &str) -> Refusal {
    Refusal::parsing(format!("XGBoost model missing required field [{name}]"))
}

/// The object `name` in `fields`.
fn within<'a>(
    fields: &Fields<'a>,
    parser: &'static str,
    name: &str,
) -> Result<Fields<'a>, Refusal> {
    Fields::some_of(parser, fields.get(name).ok_or_else(|| missing(name))?)
}

/// Reads a whole model as `XGBoost` saves it, whose trees name their features by their places in `feature_names`.
pub(super) fn raw(places: &Places, definition: &Value) -> Result<Kind, Refusal> {
    let model = Fields::some_of("xgboost_definition", definition)?;
    let learner = within(&model, "xgboost_learner", "learner")?;
    let names = learner.texts("feature_names")?;
    let names = names.ok_or_else(|| missing("feature_names"))?;
    let unknown: Vec<&str> = names
        .iter()
        .map(String::as_str)
        .filter(|name| !places.contains_key(name))
        .collect();
    if !unknown.is_empty() {
        return Err(Refusal::parsing(format!(
            "Unknown features in model: [{}]",
            unknown.join(", ")
        )));
    }
    let types = learner.texts("feature_types")?;
    let types = types.ok_or_else(|| missing("feature_types"))?;
    if types.len() != names.len() {
        return Err(Refusal::parsing(
            "Feature names list and feature types list must have the same length",
        ));
    }
    if let Some(other) = types.iter().find(|name| *name != "float") {
        return Err(Refusal::parsing(format!(
            "Only float feature types are supported because scores are always float32. Found feature type [{other}] in model"
        )));
    }
    let objective = within(&learner, "xgboost_objective", "objective")?;
    let objective = objective.text("name")?.ok_or_else(|| missing("name"))?;
    let booster = within(&learner, "xgboost_gradient_booster", "gradient_booster")?;
    let forest = within(&booster, "xgboost_model", "model")?;
    let features: Vec<usize> = names.iter().map(|name| places[name.as_str()]).collect();
    let mut trees = Trees::new(Left::Below);
    for tree in forest.values("trees")?.ok_or_else(|| missing("trees"))? {
        trees.plant_all(raw_nodes(&features, tree)?)?;
    }
    Ok(Kind::XgBoost {
        trees,
        is_logistic: is_logistic(&objective)?,
        missing_as_zero: model.boolean("missing_as_zero")?.unwrap_or_default(),
    })
}

/// The nodes of a saved `tree`, which has a list for each thing that a node has.
fn raw_nodes(features: &[usize], tree: &Value) -> Result<Vec<Node>, Refusal> {
    let fields = Fields::some_of("xgboost_tree", tree)?;
    let missing =
        |name: &str| Refusal::parsing(format!("[xgboost_tree] [{name}] is missing or too short"));
    let wholes = |name: &'static str| fields.wholes(name)?.ok_or_else(|| missing(name));
    let numbers = |name: &'static str| fields.numbers(name)?.ok_or_else(|| missing(name));
    let (left, right) = (wholes("left_children")?, wholes("right_children")?);
    let (indices, conditions) = (wholes("split_indices")?, numbers("split_conditions")?);
    let weights = numbers("base_weights")?;
    let missing_left = fields.wholes("default_left")?;
    let place = |id: i64| usize::try_from(id).unwrap_or(usize::MAX);
    let mut nodes = Vec::with_capacity(left.len());
    for (at, left) in left.iter().enumerate() {
        let right = right.get(at).ok_or_else(|| missing("right_children"))?;
        if *left == -1 || *right == -1 {
            let output = weights.get(at).ok_or_else(|| missing("base_weights"))?;
            nodes.push(Node::Leaf(*output));
            continue;
        }
        let index = indices.get(at).ok_or_else(|| missing("split_indices"))?;
        let feature = features.get(AsPrimitive::<usize>::as_(*index));
        let threshold = conditions.get(at);
        nodes.push(Node::Split(Split {
            feature: *feature.ok_or_else(|| missing("split_indices"))?,
            threshold: *threshold.ok_or_else(|| missing("split_conditions"))?,
            left: place(*left),
            right: place(*right),
            missing_left: missing_left
                .as_ref()
                .is_some_and(|left| left.get(at) == Some(&1)),
        }));
    }
    Ok(nodes)
}
