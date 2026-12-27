//! Aggregations on the columns of objects (ADR 0277) find what reading each document's `_source` does.

use std::sync::Arc;

use rstest::{fixture, rstest};
use serde_json::{Map, Value, json};

use super::{Level, Source, kept};
use crate::{
    aggs::{plan, reader::Reader},
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    json_tree,
    mapping::Mappings,
    restrict::{Restriction, Restrictions, apply},
    search::{self, compile::Context, request},
    shard::Change,
};

/// Numbers that look random and are the same each time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % sides
    }

    /// None, one or several of what `make` makes.
    fn some(&mut self, make: impl Fn(usize) -> Value) -> Value {
        match self.roll(6) {
            0 => Value::Null,
            1 => json!([make(self.roll(5)), make(self.roll(5))]),
            2 => json!([]),
            _ => make(self.roll(40)),
        }
    }
}

struct Index {
    _dir: tempfile::TempDir,
    engine: Engine,
}

fn index(mappings: &Value) -> Index {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("a").unwrap();
    meta.mappings = Mappings::parse(mappings).unwrap();
    engine.catalog().create(meta).unwrap();
    Index { _dir: dir, engine }
}

fn mappings() -> Value {
    json!({"properties": {
        "n": {"type": "long"}, "tag": {"type": "keyword"},
        "copied": {"type": "keyword"},
        "c": {"type": "nested", "properties": {
            "id": {"type": "long"}, "k": {"type": "keyword"}, "every": {"type": "keyword"}, "p": {"type": "long"},
            "d": {"type": "double"}, "on": {"type": "date"}, "is": {"type": "boolean"}, "ip": {"type": "ip"},
            "at": {"type": "geo_point"}, "big": {"type": "unsigned_long"}, "x": {"type": "text"},
            "stored": {"type": "keyword", "index": false}, "short": {"type": "keyword", "ignore_above": 2},
            "from": {"type": "keyword", "copy_to": "c.to"}, "to": {"type": "keyword"},
            "o": {"properties": {"q": {"type": "integer"}}}, "r": {"type": "integer_range"},
            "in": {"type": "nested", "properties": {
                "v": {"type": "long"}, "t": {"type": "keyword"}, "x": {"type": "text"},
                "last": {"type": "nested", "properties": {"w": {"type": "long"}}},
            }},
        }},
    }})
}

fn document(dice: &mut Dice, number: usize) -> Value {
    let count = if number == 9 { 70 } else { dice.roll(5) };
    let objects = (0..count).map(|_| {
        let inner = (0..dice.roll(4)).map(|_| {
            let last: Vec<Value> = (0..dice.roll(3)).map(|w| json!({ "w": w })).collect();
            let x = dice.some(|n| json!(format!("w{n} w{}", n % 3)));
            json!({"v": dice.some(|n| json!(n)), "t": format!("t{}", dice.roll(4)), "x": x, "last": last})
        });
        let inner: Vec<Value> = inner.collect();
        json!({
            "id": dice.roll(100), "every": format!("e{}", dice.roll(6)),
            "k": dice.some(|n| json!(format!("k{n}"))), "p": dice.some(|n| json!(n)),
            "d": dice.some(|n| json!(f64::from(u8::try_from(n).unwrap()) / 8.0)), "is": dice.some(|n| json!(n % 2 == 0)),
            "on": dice.some(|n| json!(format!("2024-{:02}-11T10:00:00Z", n % 12 + 1))),
            "ip": dice.some(|n| json!(format!("10.0.0.{n}"))), "x": dice.some(|n| json!(format!("w{n}"))),
            "at": dice.some(|n| json!({"lat": n, "lon": 2 * n})), "big": dice.some(|n| json!(u64::MAX - n as u64)),
            "stored": dice.some(|n| json!(format!("s{n}"))), "short": dice.some(|n| json!(format!("s{n}"))),
            "from": dice.some(|n| json!(format!("f{n}"))), "to": dice.some(|n| json!(format!("t{n}"))),
            "o": dice.some(|n| json!({"q": n})), "in": inner, "r": dice.some(|n| json!({"gte": n, "lte": n + 3})),
        })
    });
    let objects: Vec<Value> = objects.collect();
    json!({"n": number, "tag": format!("t{}", dice.roll(4)), "c": objects})
}

/// Several segments, with documents that are deleted and written again.
#[fixture]
fn random() -> Index {
    let index = index(&mappings());
    let mut dice = Dice(11);
    for number in 0..400 {
        index.write(number, &document(&mut dice, number));
        if number % 150 == 149 {
            index.engine.refresh("a").unwrap();
        }
        if number % 7 == 6 {
            let earlier = dice.roll(number);
            index.write(earlier, &document(&mut dice, earlier));
        }
    }
    index.engine.refresh("a").unwrap();
    index
}

impl Index {
    fn write(&self, number: usize, document: &Value) {
        let id = number.to_string();
        let (_, shard) = self.engine.index_for("a", &id).unwrap();
        let source = document.to_string();
        shard.write(&id, |_| Ok(Change::Index(source))).unwrap();
    }

    fn found(&self, aggs: &Value, restriction: Restriction) -> Map<String, Value> {
        let (targets, filters) = self.engine.search_targets("a").unwrap();
        let restrictions = Restrictions::from([("a".to_owned(), restriction)]);
        let (targets, filters) = apply(targets, filters, &restrictions);
        let query = json!({"range": {"n": {"gte": 3}}});
        let body = json!({"size": 0, "query": query, "aggs": aggs}).to_string();
        let mut parsed =
            request::search(Some(&json_tree::parse(&body).unwrap()), None, None).unwrap();
        parsed.filters = filters;
        search::search(&targets, &parsed)
            .unwrap()
            .aggregations
            .unwrap()
    }

    /// Whether columns answer the first of `aggs` in each segment.
    fn kept(&self, aggs: &Value) -> Vec<bool> {
        let body = json!({ "aggs": aggs }).to_string();
        let request = request::search(Some(&json_tree::parse(&body).unwrap()), None, None);
        let aggs = request.unwrap().aggs.unwrap();
        let (targets, _) = self.engine.search_targets("a").unwrap();
        let (meta, shard) = &targets[0];
        let searcher = shard.searcher();
        let source = Source::new(meta, &Context::of((meta, shard), &searcher, 0));
        let plans = plan::resolve(&aggs, &meta.mappings, None).unwrap();
        let segments = (0..).zip(searcher.segment_readers());
        let kept = segments.map(|(ordinal, segment)| {
            let mut readers = Reader::open(&aggs, &plans, segment, ordinal, true).unwrap();
            let level = Arc::new(Level::root(segment, ordinal));
            kept::open(&aggs, &plans, &mut readers, &source, &level, segment).unwrap();
            readers[0].is_kept
        });
        kept.collect()
    }
}

/// What a user sees for whom every document's `_source` is read.
fn reading() -> Restriction {
    Restriction::new(Vec::new(), &[vec!["*".to_owned()]])
}

#[rstest]
#[case::nothing(json!({}))]
#[case::terms(json!({"a": {"terms": {"field": "c.k", "size": 50}, "aggs": {"b": {"avg": {"field": "c.p"}}}}}))]
#[case::every(json!({"a": {"terms": {"field": "c.every"}, "aggs": {"b": {"sum": {"field": "c.id"}}}}}))]
#[case::numbers(json!({"a": {"stats": {"field": "c.p"}}, "b": {"extended_stats": {"field": "c.d"}}, "c": {"max": {"field": "c.big"}}}))]
#[case::counts(json!({"a": {"value_count": {"field": "c.ip"}}, "b": {"cardinality": {"field": "c.k"}}, "c": {"missing": {"field": "c.on"}}}))]
#[case::missing(json!({"a": {"terms": {"field": "c.k", "missing": "none", "size": 50}}, "b": {"sum": {"field": "c.p", "missing": 3}}}))]
#[case::places(json!({"a": {"geo_bounds": {"field": "c.at"}}, "b": {"geohash_grid": {"field": "c.at", "precision": 2}}}))]
#[case::addresses(json!({"a": {"ip_range": {"field": "c.ip", "ranges": [{"to": "10.0.0.9"}, {"from": "10.0.0.9"}]}}}))]
#[case::histogram(json!({"a": {"histogram": {"field": "c.p", "interval": 5}, "aggs": {"b": {"max": {"field": "c.id"}}}}}))]
#[case::dates(json!({"a": {"date_histogram": {"field": "c.on", "calendar_interval": "month"}, "aggs": {"b": {"terms": {"field": "c.is"}}}}}))]
#[case::auto_dates(json!({"a": {"auto_date_histogram": {"field": "c.on", "buckets": 3}}}))]
#[case::ranges(json!({"a": {"range": {"field": "c.d", "ranges": [{"to": 2}, {"from": 1}]}, "aggs": {"b": {"percentiles": {"field": "c.p"}}}}}))]
#[case::filter(json!({"a": {"filter": {"range": {"c.p": {"gte": 4}}}, "aggs": {"b": {"avg": {"field": "c.id"}}}}}))]
#[case::not(json!({"a": {"filter": {"bool": {"must_not": [{"terms": {"c.k": ["k1", "k2"]}}], "should": [{"exists": {"field": "c.p"}}, {"term": {"c.is": true}}]}}}}))]
#[case::two_of_three(json!({"a": {"filter": {"bool": {"should": [{"term": {"c.k": "k1"}}, {"term": {"c.is": true}}, {"range": {"c.p": {"lt": 5}}}], "minimum_should_match": 2}}}}))]
#[case::filters(json!({"a": {"filters": {"filters": {"x": {"term": {"c.k": "k3"}}, "y": {"range": {"c.on": {"lt": "2024-05-01"}}}, "z": {"match_all": {}}}, "other_bucket": true}, "aggs": {"b": {"sum": {"field": "c.p"}}}}}))]
#[case::matrix(json!({"a": {"adjacency_matrix": {"filters": {"x": {"term": {"c.k": "k3"}}, "y": {"range": {"c.p": {"lt": 9}}}}}}}))]
#[case::within(json!({"a": {"terms": {"field": "c.is"}, "aggs": {"b": {"filter": {"term": {"c.every": "e1"}}, "aggs": {"d": {"stats": {"field": "c.p"}}}}}}}))]
#[case::copied(json!({"a": {"terms": {"field": "c.to", "size": 100}, "aggs": {"b": {"max": {"field": "c.id"}}}}}))]
#[case::rare(json!({"a": {"rare_terms": {"field": "c.k", "max_doc_count": 30}}, "b": {"terms": {"field": "c.stored"}}, "c": {"terms": {"field": "c.short"}}}))]
#[case::objects(json!({"a": {"terms": {"field": "c.o.q", "include": [1, 2, 3]}}}))]
#[case::back(json!({"a": {"terms": {"field": "c.k"}, "aggs": {"b": {"reverse_nested": {}, "aggs": {"d": {"terms": {"field": "tag"}}, "e": {"avg": {"field": "n"}}}}}}}))]
#[case::back_filtered(json!({"b": {"reverse_nested": {}, "aggs": {"d": {"filter": {"term": {"tag": "t1"}}, "aggs": {"e": {"max": {"field": "n"}}}}}}}))]
#[case::there_again(json!({"a": {"terms": {"field": "c.is"}, "aggs": {"b": {"reverse_nested": {}, "aggs": {"d": {"nested": {"path": "c"}, "aggs": {"e": {"sum": {"field": "c.id"}}}}}}}}}))]
#[case::there_by_source(json!({"a": {"terms": {"field": "c.is"}, "aggs": {"b": {"reverse_nested": {}, "aggs": {"d": {"nested": {"path": "c"}, "aggs": {"e": {"nested": {"path": "c.in"}, "aggs": {"f": {"sum": {"field": "c.in.v"}}}}}}}}}}}))]
fn columns_tell_what_objects_have(random: Index, #[case] inside: Value) {
    let nested = json!({"nested": {"path": "c"}, "aggs": inside});
    for aggs in [
        json!({"in": nested}),
        json!({"of": {"terms": {"field": "tag"}, "aggs": {"in": nested}}}),
        json!({"of": {"filter": {"range": {"n": {"lt": 200}}}, "aggs": {"in": nested}}}),
    ] {
        let told = random.found(&aggs, Restriction::default());
        assert_eq!(told, random.found(&aggs, reading()), "{aggs}");
    }
    assert_eq!(random.kept(&json!({"in": nested})), [true; 3]);
}

/// What the columns do not have is read from each document.
#[rstest]
#[case::documents_elsewhere(json!({"a": {"children": {"type": "other"}}}))]
#[case::ranges(json!({"a": {"histogram": {"field": "c.r", "interval": 5}}}))]
#[case::ids(json!({"a": {"value_count": {"field": "_id"}}}))]
fn other_objects_are_read(random: Index, #[case] inside: Value) {
    let aggs = json!({"in": {"nested": {"path": "c"}, "aggs": inside}});
    let told = random.found(&aggs, Restriction::default());
    assert_eq!(told, random.found(&aggs, reading()), "{aggs}");
    assert_eq!(random.kept(&aggs), [false; 3]);
}

/// From the documents to objects in objects, from these to those in them, and back to any of them (ADR 0281).
#[rstest]
#[case::direct("c.in", json!({"a": {"sum": {"field": "c.in.v"}}, "b": {"terms": {"field": "c.in.v"}, "aggs": {"c": {"reverse_nested": {}}}}}))]
#[case::to_the_last("c.in.last", json!({"a": {"stats": {"field": "c.in.last.w"}}}))]
#[case::on("c", json!({"a": {"nested": {"path": "c.in"}, "aggs": {"b": {"sum": {"field": "c.in.v"}}}}}))]
#[case::on_from_buckets("c", json!({"a": {"terms": {"field": "c.k"}, "aggs": {"b": {"nested": {"path": "c.in"}, "aggs": {"d": {"terms": {"field": "c.in.t"}, "aggs": {"e": {"avg": {"field": "c.in.v"}}}}}}}}}))]
#[case::on_from_a_filter("c", json!({"a": {"filter": {"range": {"c.p": {"gte": 5}}}, "aggs": {"b": {"nested": {"path": "c.in"}, "aggs": {"d": {"filter": {"term": {"c.in.t": "t1"}}, "aggs": {"e": {"max": {"field": "c.in.v"}}}}}}}}}))]
#[case::over_one("c", json!({"a": {"nested": {"path": "c.in.last"}, "aggs": {"b": {"terms": {"field": "c.in.last.w"}}}}}))]
#[case::twice("c", json!({"a": {"nested": {"path": "c.in"}, "aggs": {"b": {"nested": {"path": "c.in.last"}, "aggs": {"d": {"terms": {"field": "c.in.last.w"}, "aggs": {"e": {"reverse_nested": {"path": "c.in"}, "aggs": {"f": {"terms": {"field": "c.in.t"}}}}}}}}}}}))]
#[case::back_to_the_first("c.in", json!({"a": {"terms": {"field": "c.in.t"}, "aggs": {"b": {"reverse_nested": {"path": "c"}, "aggs": {"d": {"max": {"field": "c.id"}}}}}}}))]
#[case::back_over_one("c.in.last", json!({"a": {"terms": {"field": "c.in.last.w"}, "aggs": {"b": {"reverse_nested": {"path": "c"}, "aggs": {"d": {"terms": {"field": "c.every"}}}}}}}))]
#[case::back_to_documents("c", json!({"a": {"nested": {"path": "c.in"}, "aggs": {"b": {"terms": {"field": "c.in.t"}, "aggs": {"d": {"reverse_nested": {}, "aggs": {"e": {"terms": {"field": "tag"}}}}}}}}}))]
#[case::back_and_there("c.in", json!({"a": {"reverse_nested": {"path": "c"}, "aggs": {"b": {"nested": {"path": "c.in"}, "aggs": {"d": {"value_count": {"field": "c.in.v"}}}}}}}))]
#[case::nowhere("c", json!({"a": {"nested": {"path": "c.none"}, "aggs": {"b": {"max": {"field": "c.none.v"}}}}}))]
fn columns_lead_from_objects_to_objects(random: Index, #[case] path: &str, #[case] inside: Value) {
    let nested = json!({"nested": {"path": path}, "aggs": inside});
    for aggs in [
        json!({"in": nested}),
        json!({"of": {"terms": {"field": "tag"}, "aggs": {"in": nested}}}),
    ] {
        let told = random.found(&aggs, Restriction::default());
        assert_eq!(told, random.found(&aggs, reading()), "{aggs}");
    }
    assert_eq!(random.kept(&json!({"in": nested})), [true; 3]);
}

/// A segment with a document of more objects than there are bits for is read, when words or objects inside are asked for.
#[rstest]
#[case::words("c", json!({"a": {"filter": {"match": {"c.x": "w1 w2"}}}}))]
#[case::objects_inside("c", json!({"a": {"filter": {"nested": {"path": "c.in", "query": {"term": {"c.in.v": 3}}}}}}))]
#[case::words_inside("c", json!({"a": {"nested": {"path": "c.in"}, "aggs": {"b": {"filter": {"match": {"c.in.x": "w1"}}}}}}))]
#[case::words_around("c.in", json!({"a": {"reverse_nested": {"path": "c"}, "aggs": {"b": {"filter": {"match": {"c.x": "w1 w2"}}}}}}))]
fn a_document_of_many_objects_is_read(random: Index, #[case] path: &str, #[case] inside: Value) {
    let aggs = json!({"in": {"nested": {"path": path}, "aggs": inside}});
    let told = random.found(&aggs, Restriction::default());
    assert_eq!(told, random.found(&aggs, reading()));
    let read = random.kept(&aggs).into_iter().filter(|is_kept| !is_kept);
    assert_eq!(read.count(), 1);
}

/// The same documents, but for the one with more objects than there are bits for.
#[fixture]
fn few() -> Index {
    let index = index(&mappings());
    let mut dice = Dice(17);
    for number in 10..400 {
        index.write(number, &document(&mut dice, number));
        if number % 150 == 149 {
            index.engine.refresh("a").unwrap();
        }
    }
    index.engine.refresh("a").unwrap();
    index
}

/// Words, and the objects inside, are told from the document that the objects are in (ADR 0282). A field that is not
/// theirs has no value.
#[rstest]
#[case::words(json!({"a": {"filter": {"match": {"c.x": "w1 w2"}}, "aggs": {"b": {"stats": {"field": "c.id"}}}}}))]
#[case::without_a_word(json!({"a": {"filter": {"bool": {"filter": {"range": {"c.p": {"gte": 4}}}, "must_not": {"match": {"c.x": "w1"}}}}, "aggs": {"b": {"reverse_nested": {}}}}}))]
#[case::by_a_word(json!({"a": {"terms": {"field": "c.is"}, "aggs": {"b": {"filters": {"filters": {"x": {"term": {"c.x": "w1"}}, "y": {"prefix": {"c.x": "w2"}}}}, "aggs": {"d": {"max": {"field": "c.p"}}}}}}}))]
#[case::objects_inside(json!({"a": {"filter": {"nested": {"path": "c.in", "query": {"range": {"c.in.v": {"gte": 3}}}}}, "aggs": {"b": {"avg": {"field": "c.id"}}}}}))]
#[case::words_inside(json!({"a": {"nested": {"path": "c.in"}, "aggs": {"b": {"filter": {"match": {"c.in.x": "w1 w3"}}, "aggs": {"d": {"max": {"field": "c.in.v"}}}}}}}))]
#[case::field_outside(json!({"a": {"max": {"field": "n"}}, "b": {"terms": {"field": "tag", "missing": "none"}}, "c": {"missing": {"field": "n"}}}))]
#[case::deeper_field(json!({"a": {"sum": {"field": "c.in.v"}}, "b": {"value_count": {"field": "c.in.t"}}}))]
fn documents_tell_of_their_objects(few: Index, #[case] inside: Value) {
    let nested = json!({"nested": {"path": "c"}, "aggs": inside});
    for aggs in [
        json!({"in": nested}),
        json!({"of": {"terms": {"field": "tag"}, "aggs": {"in": nested}}}),
    ] {
        let told = few.found(&aggs, Restriction::default());
        assert_eq!(told, few.found(&aggs, reading()), "{aggs}");
    }
    assert_eq!(few.kept(&json!({"in": nested})), [true; 3]);
}

/// A document whose values do not say which object they are in, in one segment of two.
#[rstest]
#[case::given_by_a_dotted_name(json!({"c": [{"p": 1}, {"p": 2}], "c.p": 3}), 1)]
#[case::given_twice(json!({"c": [{"p": [1, 2]}, {}]}), 2)]
#[case::without_objects(json!({"n": 3}), 2)]
fn documents_that_columns_cannot_tell_of_are_read(#[case] document: Value, #[case] kept: usize) {
    let index = index(&mappings());
    index.write(1, &json!({"n": 5, "c": [{"p": 4}, {"p": 6}]}));
    index.engine.refresh("a").unwrap();
    index.write(2, &json!({"n": 5, "c": [{"p": 5}]}));
    index.write(3, &document);
    index.engine.refresh("a").unwrap();
    let inside = json!({"a": {"stats": {"field": "c.p"}}, "b": {"terms": {"field": "c.p"}}});
    let aggs = json!({"in": {"nested": {"path": "c"}, "aggs": inside}});
    let is_kept = index.kept(&aggs).into_iter();
    assert_eq!(is_kept.filter(|is_kept| *is_kept).count(), kept);
    let whole = json!({ "all": {"global": {}, "aggs": aggs} });
    assert_eq!(
        index.found(&whole, Restriction::default()),
        index.found(&whole, reading())
    );
}
