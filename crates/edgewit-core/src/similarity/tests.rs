//! What OpenSearch 3.10.1 answered on one index, each of whose fields has another similarity.

use std::sync::LazyLock;

use rstest::rstest;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Definitions, Formula, Length, Similarity, Weighing};
use crate::{
    catalog::{Catalog, IndexMeta},
    create_body::CreateBody,
    error::{ErrorKind, IndexError},
    search::tests::recorded::{Answer, Texts},
};

#[derive(Deserialize)]
struct Recorded {
    index: Value,
    docs: Vec<Value>,
    answers: Vec<Answer>,
}

static RECORDED: LazyLock<Recorded> =
    LazyLock::new(|| serde_json::from_str(include_str!("tests/scores.json")).unwrap());

/// The documents in an index of `shards`.
fn index(shards: u32) -> Texts {
    let mut body = RECORDED.index.clone();
    body["settings"]["number_of_shards"] = shards.into();
    let texts = Texts::new(&body, &[], &[]);
    for (id, source) in RECORDED.docs.iter().enumerate() {
        texts.write(&id.to_string(), source);
    }
    texts
}

/// On three shards each word is weighed by the counts of all with `dfs_query_then_fetch`.
#[rstest]
#[case::one(1, false)]
#[case::three(3, true)]
fn scores_are_those_of_opensearch(#[case] shards: u32, #[case] dfs: bool) {
    let index = index(shards);
    for answer in &RECORDED.answers {
        // Each shard takes the words that it has.
        if shards > 1 && answer.query.to_string().contains("top_terms_blended") {
            continue;
        }
        let found = index.found_with(&answer.query, dfs);
        assert_eq!(found, answer.rounded(), "{}", answer.query);
    }
}

/// Whether two explanations are the same, but for the last digit of a `float`.
fn is_same(one: &Value, other: &Value) -> bool {
    match (one, other) {
        (Value::Array(one), Value::Array(other)) => {
            one.len() == other.len()
                && one
                    .iter()
                    .zip(other)
                    .all(|(one, other)| is_same(one, other))
        }
        (Value::Object(one), Value::Object(other)) => {
            one.len() == other.len()
                && one
                    .iter()
                    .all(|(name, value)| other.get(name).is_some_and(|other| is_same(value, other)))
        }
        // Which document of its segment it is depends on the merges.
        (Value::String(one), Value::String(other)) => {
            one.split(" in ").next() == other.split(" in ").next()
        }
        (Value::Number(one), Value::Number(other)) if one.is_f64() && other.is_f64() => {
            let [one, other] = [one, other].map(|number| number.as_f64().unwrap());
            (one - other).abs() <= 3e-7 * one.abs().max(other.abs())
        }
        _ => one == other,
    }
}

#[test]
fn explanations_are_those_of_opensearch() {
    let index = index(1);
    let explained: Vec<(Value, String, Value)> =
        serde_json::from_str(include_str!("tests/explained.json")).unwrap();
    for (query, id, expected) in explained {
        let (matched, found) = index.explained(&query, &id);
        assert!(matched, "{query}");
        assert!(
            is_same(&found, &expected),
            "{query}: {found:#} {expected:#}"
        );
    }
}

fn defined(name: &str, settings: &Value) -> Result<Option<Similarity>, IndexError> {
    let mut definitions = Definitions::default();
    for (setting, value) in settings.as_object().unwrap() {
        let value = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned);
        definitions.set(&format!("{name}.{setting}"), Some(&value));
    }
    Ok(definitions.similarities()?.get(Some(name)))
}

#[rstest]
#[case::kind(json!({"type": "bm25"}), "Unknown Similarity type [bm25] for [s]")]
#[case::no_kind(json!({"k1": 1}), "Similarity [s] must have an associated type")]
#[case::gone(json!({"type": "classic"}), "The [classic] similarity may not be used anymore. Please use the [BM25] similarity or build a custom [scripted] similarity instead.")]
#[case::no_script(json!({"type": "scripted"}), "must specify either [source] for an inline script or [id] for a stored script")]
#[case::stored_script(json!({"type": "scripted", "script.id": "x"}), "a stored script in the similarity [s] is not supported by Edgewit: write the script itself as its [source]")]
#[case::stored_weight(json!({"type": "scripted", "script.source": "1", "weight_script.id": "x"}), "a stored script in the similarity [s] is not supported by Edgewit: write the script itself as its [source]")]
#[case::others(json!({"type": "BM25", "z": 1, "kk": 2}), "Unknown settings for similarity of type [BM25]: [kk, z]")]
#[case::others_of_boolean(json!({"type": "boolean", "k1": 1}), "Unknown settings for similarity of type [boolean]: [k1]")]
#[case::k1_below_0(json!({"type": "BM25", "k1": -1}), "illegal k1 value: -1.0, must be a non-negative finite value")]
#[case::k1_without_end(json!({"type": "LegacyBM25", "k1": 1e39}), "illegal k1 value: Infinity, must be a non-negative finite value")]
#[case::b_below_0(json!({"type": "BM25", "b": -0.1}), "illegal b value: -0.1, must be between 0 and 1")]
#[case::b_above_1(json!({"type": "BM25", "b": 1.1}), "illegal b value: 1.1, must be between 0 and 1")]
#[case::flag(json!({"type": "BM25", "discount_overlaps": "x"}), "Failed to parse value [x] as only [true] or [false] are allowed.")]
#[case::no_model(json!({"type": "DFR"}), "Unsupported BasicModel [null], expected one of [ine, in, g, if]")]
#[case::old_model(json!({"type": "DFR", "basic_model": "p"}), "Basic model [p] isn't supported anymore, please use another model.")]
#[case::effect(json!({"type": "DFR", "basic_model": "g", "after_effect": "p"}), "Unsupported AfterEffect [p], expected one of [b, l]")]
#[case::old_effect(json!({"type": "DFR", "basic_model": "g", "after_effect": "no"}), "After effect [no] isn't supported anymore, please use another effect.")]
#[case::normalization(json!({"type": "DFR", "basic_model": "g", "after_effect": "b", "normalization": "h4"}), "Unsupported Normalization [h4]")]
#[case::h1(json!({"type": "IB", "distribution": "ll", "lambda": "df", "normalization": "h1", "normalization.h1.c": -2}), "illegal c value: -2.0, must be a non-negative finite value")]
#[case::h3(json!({"type": "IB", "distribution": "ll", "lambda": "df", "normalization": "h3", "normalization.h3.c": -2}), "illegal mu value: -2.0, must be a non-negative finite value")]
#[case::z_of_0(json!({"type": "IB", "distribution": "ll", "lambda": "df", "normalization": "z", "normalization.z.z": 0}), "illegal z value: 0.0, must be in the range (0 .. 0.5)")]
#[case::z_of_a_half(json!({"type": "IB", "distribution": "ll", "lambda": "df", "normalization": "z", "normalization.z.z": 0.5}), "illegal z value: 0.5, must be in the range (0 .. 0.5)")]
#[case::distribution(json!({"type": "IB", "distribution": "x"}), "Unsupported Distribution [x]")]
#[case::lambda(json!({"type": "IB", "distribution": "ll"}), "Unsupported Lambda [null]")]
#[case::measure(json!({"type": "DFI", "independence_measure": "p"}), "Unsupported IndependenceMeasure [p], expected one of [standardized, saturated, chisquared]")]
#[case::mu(json!({"type": "LMDirichlet", "mu": -1}), "illegal mu value: -1.0, must be a non-negative finite value")]
#[case::lambda_of_0(json!({"type": "LMJelinekMercer", "lambda": 0}), "lambda must be in the range (0 .. 1]")]
#[case::lambda_above_1(json!({"type": "LMJelinekMercer", "lambda": 1.1}), "lambda must be in the range (0 .. 1]")]
fn similarities_that_are_refused(#[case] settings: Value, #[case] reason: &str) {
    assert_eq!(
        defined("s", &settings),
        Err(IndexError::illegal_argument(reason))
    );
}

#[test]
fn a_number_that_is_none() {
    let error = defined("s", &json!({"type": "BM25", "k1": "x"})).unwrap_err();
    assert_eq!(
        (error.kind, error.reason.as_str()),
        (
            ErrorKind::SettingsException,
            "Failed to parse float setting [k1] with value [x]"
        )
    );
    let cause = error.detail.unwrap().caused_by.unwrap();
    assert_eq!(cause, IndexError::number_format("x"));
}

#[rstest]
#[case::built_in(
    "BM25.k1",
    IndexError::illegal_argument(
        "illegal value for [index.similarity.BM25] cannot redefine built-in similarity"
    )
)]
#[case::no_setting(
    "s",
    IndexError::settings(
        "Failed to get setting group for [] setting prefix and setting [s] because of a missing '.'"
    )
)]
fn names_that_are_refused(#[case] key: &str, #[case] expected: IndexError) {
    let mut definitions = Definitions::default();
    definitions.set(key, Some("1"));
    assert_eq!(definitions.similarities(), Err(expected));
}

/// The largest and the smallest numbers that a formula takes.
#[rstest]
#[case::bm25(json!({"type": "BM25", "k1": 0, "b": 1}), Formula::Bm25 { k1: 0.0, b: 1.0 })]
#[case::legacy(json!({"type": "LegacyBM25", "b": 0}), Formula::LegacyBm25 { k1: 1.2, b: 0.0 })]
#[case::dirichlet(json!({"type": "LMDirichlet", "mu": 0}), Formula::Dirichlet { mu: 0.0 })]
#[case::jelinek_mercer(json!({"type": "LMJelinekMercer", "lambda": 1}), Formula::JelinekMercer { lambda: 1.0 })]
fn numbers_at_the_edge(#[case] settings: Value, #[case] expected: Formula) {
    let found = defined("s", &settings).unwrap().unwrap();
    assert_eq!(found.formula, expected);
}

#[test]
fn a_setting_that_is_taken_back() {
    let mut definitions = Definitions::default();
    definitions.set("s.type", Some("boolean"));
    assert_eq!(definitions.render(), json!({"s": {"type": "boolean"}}));
    assert!(!definitions.is_empty());
    definitions.set("s.type", None);
    assert!(definitions.is_empty());
}

fn created(named: &str) -> Result<IndexMeta, IndexError> {
    let body = json!({
        "settings": {"similarity": {"s": {"type": "LMJelinekMercer", "lambda": 0.5}}},
        "mappings": {"properties": {"o": {"properties": {"t": {"type": "text", "similarity": named}}}}},
    });
    let body = CreateBody::parse(body.to_string().as_bytes())?;
    let mut meta = IndexMeta::new("i")?;
    (meta.settings, meta.mappings) = (body.settings, body.mappings);
    Ok(meta)
}

#[test]
fn a_field_that_names_none() {
    let error = created("r").unwrap_err();
    let reason = "Unknown Similarity type [r] for field [t]";
    assert_eq!(
        error.reason,
        format!("Failed to parse mapping [_doc]: {reason}")
    );
    assert_eq!(error.detail.unwrap().caused_by.unwrap().reason, reason);
}

/// The catalog keeps the settings; the fields find what they name in them again.
#[test]
fn a_node_that_starts_again() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    catalog.create(created("s").unwrap()).unwrap();
    let again = Catalog::open(dir.path()).unwrap();
    let meta = again.get("i").unwrap();
    let formula = Formula::JelinekMercer { lambda: 0.5 };
    assert_eq!(meta.mappings.weighing("o.t").formula, formula);
}

/// Searches skip blocks of documents only where a word cannot score more than their bounds say.
#[rstest]
#[case::bm25(Formula::default(), Length::Places, true)]
#[case::every_text_alike(Formula::default(), Length::One, true)]
#[case::other_lengths(Formula::default(), Length::Words, false)]
#[case::other_formula(Formula::Dirichlet { mu: 2000.0 }, Length::Places, false)]
fn what_blocks_bound(#[case] formula: Formula, #[case] length: Length, #[case] expected: bool) {
    assert_eq!(Weighing { formula, length }.is_bounded(), expected);
}
