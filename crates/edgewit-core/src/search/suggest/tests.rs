//! What a shard suggests: `tests/found.jsonl` has suggestions chosen by hand and at random, with what OpenSearch 3.10.1
//! answered. More are in the compat tests (`suggest.rs`).

use std::sync::Arc;

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{
    catalog::{Catalog, IndexMeta},
    create_body::CreateBody,
    engine::Engine,
    error::IndexError,
    json_tree,
    search::{SearchResult, Target, request, search},
    shard::Change,
};

const TEXTS: [&str; 12] = [
    "noble prize winner",
    "nobel prize for physics",
    "the nobel prize",
    "xorr the god jewel",
    "american football team",
    "football is american",
    "amsterdam americas",
    "warning lights warned",
    "nobel laureate noble cause",
    "the quick brown fox jumps",
    "quick brown foxes jumped over lazy dogs",
    "prize prices price prized",
];

pub(super) struct Texts {
    _dir: TempDir,
    engine: Engine,
}

/// An empty index of texts: `t` as words, as up to three words together, as two together and backwards, and the first
/// word `k`.
fn empty() -> Texts {
    let of =
        |filters: &[&str]| json!({"type": "custom", "tokenizer": "standard", "filter": filters});
    let analysis = json!({
        "filter": {
            "sh": {"type": "shingle", "min_shingle_size": 2, "max_shingle_size": 3},
            "sh2": {
                "type": "shingle", "min_shingle_size": 2, "max_shingle_size": 2, "output_unigrams": false
            }
        },
        "analyzer": {
            "tri": of(&["lowercase", "sh"]), "bi": of(&["lowercase", "sh2"]),
            "rev": of(&["lowercase", "reverse"])
        }
    });
    let text = |analyzer: &str| json!({"type": "text", "analyzer": analyzer});
    let mappings = json!({"properties": {
        "t": {"type": "text", "fields": {"tri": text("tri"), "rev": text("rev"), "bi": text("bi")}},
        "k": {"type": "keyword"}, "n": {"type": "integer"}
    }});
    index(&json!({"settings": {"analysis": analysis}, "mappings": mappings}))
}

/// The empty index that `body` creates.
pub(super) fn index(body: &Value) -> Texts {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let created = CreateBody::parse(body.to_string().as_bytes()).unwrap();
    let mut meta = IndexMeta::new("i").unwrap();
    (meta.settings, meta.mappings) = (created.settings, created.mappings);
    engine.create_index(&meta).unwrap();
    Texts { _dir: dir, engine }
}

#[fixture]
fn texts() -> Texts {
    Texts::of(&[&TEXTS])
}

impl Texts {
    /// An index with a segment for each list of texts.
    fn of(segments: &[&[&str]]) -> Self {
        let texts = empty();
        let mut id = 0;
        for segment in segments {
            for text in *segment {
                texts.put(&id.to_string(), text);
                id += 1;
            }
            texts.engine.refresh("i").unwrap();
        }
        texts
    }

    fn put(&self, id: &str, text: &str) {
        self.add(id, &json!({"t": text, "k": text.split(' ').next(), "n": 1}));
    }

    pub(super) fn add(&self, id: &str, doc: &Value) {
        let source = doc.to_string();
        let (_, shard) = self.engine.index_for("i", id).unwrap();
        shard.write(id, |_| Ok(Change::Index(source))).unwrap();
    }

    fn targets(&self) -> Vec<Target> {
        self.engine.targets("i").unwrap()
    }

    pub(super) fn refresh(&self) {
        self.engine.refresh("i").unwrap();
    }

    pub(super) fn search(&self, body: &str) -> Result<SearchResult, IndexError> {
        let node = json_tree::parse(body).unwrap();
        let request = request::search(Some(&node), None, None)?;
        search(&self.targets(), &request)
    }

    /// Each entry of the suggestions that `body` asks for as `[text, offset, length, [[text, score, freq or highlighted], …]]`; or the reason
    /// of the error.
    fn suggested(&self, body: &str) -> Value {
        let found = match self.search(body) {
            Ok(found) => found.suggest,
            Err(error) => {
                let cause = error.detail.and_then(|detail| detail.cause);
                let reason = cause.map_or(error.reason, |cause| cause.reason);
                return reason.into();
            }
        };
        let option = |option: &Value| {
            let said = option.get("freq").or_else(|| option.get("highlighted"));
            json!([option["text"], option["score"], said])
        };
        let entry = |entry: &Value| {
            let options = entry["options"].as_array().unwrap().iter().map(option);
            let options: Vec<Value> = options.collect();
            json!([entry["text"], entry["offset"], entry["length"], options])
        };
        let of = |(name, entries): (String, Value)| {
            let entries: Vec<Value> = entries.as_array().unwrap().iter().map(entry).collect();
            (name, Value::Array(entries))
        };
        found.map_or(Value::Null, |found| {
            Value::Object(found.into_iter().map(of).collect())
        })
    }
}

/// Every other line is a body, and the one after it what [`Texts::suggested`] shows.
#[rstest]
fn a_shard_suggests_what_opensearch_suggests(texts: Texts) {
    let mut lines = include_str!("tests/found.jsonl").lines();
    while let (Some(body), Some(expected)) = (lines.next(), lines.next()) {
        let expected: Value = serde_json::from_str(expected).unwrap();
        assert_eq!(texts.suggested(body), expected, "{body}");
    }
}

/// With more than one segment, a word's likelihood counts documents in place of different words, as OpenSearch's does.
#[rstest]
fn two_segments_count_documents(texts: Texts) {
    let body = json!({"suggest": {"s": {"text": "nobl prixe", "phrase": {
        "field": "t.tri", "max_errors": 2, "size": 1, "smoothing": {"laplace": {"alpha": 0.5}}
    }}}})
    .to_string();
    let options =
        |score: f64| json!({"s": [["nobl prixe", 0, 10, [["nobel prize", score, null]]]]});
    assert_eq!(texts.suggested(&body), options(0.045_565_315));

    let texts = Texts::of(&[&TEXTS[..6], &TEXTS[6..]]);

    assert_eq!(texts.suggested(&body), options(0.104_844_97));
}

/// A search with a query, or with aggregations, has hits beside its suggestions.
#[rstest]
#[case::alone(json!({}), 0)]
#[case::with_a_query(json!({"query": {"match": {"t": "prize"}}}), 4)]
#[case::with_aggregations(json!({"aggs": {"n": {"max": {"field": "n"}}}}), 10)]
#[case::collapsed(json!({"query": {"match": {"t": "prize"}}, "collapse": {"field": "k"}}), 4)]
fn a_search_has_hits_beside_its_suggestions(
    texts: Texts,
    #[case] rest: Value,
    #[case] hits: usize,
) {
    let mut body = rest;
    body["suggest"] = json!({"s": {"text": "nobl", "term": {"field": "t"}}});

    let found = texts.search(&body.to_string()).unwrap();

    assert_eq!(found.hits.len(), hits);
    let options = &found.suggest.unwrap()["s"][0]["options"];
    assert_eq!(
        options[0],
        json!({"text": "nobel", "score": 0.75, "freq": 3})
    );
}

/// Letters beyond 16 bits are two units long, as in Java.
#[rstest]
fn places_count_utf16_units(texts: Texts) {
    let body = json!({"suggest": {"s": {"text": "\u{1d4b3}\u{e9} nobl", "term": {"field": "t"}}}})
        .to_string();

    let shown = texts.suggested(&body);

    let entries = shown["s"].as_array().unwrap().iter();
    let places: Vec<Value> = entries.map(|entry| json!([entry[1], entry[2]])).collect();
    assert_eq!(places, [json!([0, 3]), json!([4, 4])]);
}
