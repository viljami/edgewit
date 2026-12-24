//! Aggregations, sorts and scores of a hidden field answer as those of one that no document has.

use rstest::rstest;
use serde_json::{Value, json};

use super::{People, Restriction, people};
use crate::{catalog::IndexMeta, mapping::Mappings, shard::Change};

/// The fields the documents have, each of another type. `f` stands for one of them in an aggregation.
const FIELDS: [&str; 8] = ["ip", "k", "n", "u", "d", "at", "b", "p"];

/// Three documents with a value of each of the [`FIELDS`], and a restriction that hides these.
fn typed() -> (People, Restriction) {
    let people = people();
    let mut meta = IndexMeta::new("typed").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "one": {"type": "long"}, "ip": {"type": "ip"}, "k": {"type": "keyword"}, "n": {"type": "long"},
        "u": {"type": "unsigned_long"}, "d": {"type": "double"}, "at": {"type": "date"},
        "b": {"type": "boolean"}, "p": {"type": "geo_point"},
    }}))
    .unwrap();
    people.engine.catalog().create(meta).unwrap();
    for id in 0..3 {
        let source = json!({
            "one": 1, "ip": "7.7.7.7", "k": "x", "n": id, "u": 5, "d": 1.5, "at": "2024-01-01", "b": true, "p": "2,2",
        });
        let id = id.to_string();
        let (_, shard) = people.engine.index_for("typed", &id).unwrap();
        shard
            .write(&id, |_| Ok(Change::Index(source.to_string())))
            .unwrap();
    }
    people.engine.refresh("typed").unwrap();
    let hidden: Vec<String> = FIELDS.iter().map(|field| format!("~{field}")).collect();
    (people, Restriction::new(Vec::new(), &[hidden]))
}

#[rstest]
#[case::terms(json!({"terms": {"field": "f"}}), &[json!("7.7.7.7"), json!(1)])]
#[case::every_term(json!({"terms": {"field": "f", "min_doc_count": 0}}), &[json!("7.7.7.7"), json!(1)])]
#[case::cardinality(json!({"cardinality": {"field": "f"}}), &[json!("x"), json!(1)])]
#[case::count(json!({"value_count": {"field": "f"}}), &[json!("x"), json!(1)])]
#[case::missing(json!({"missing": {"field": "f"}}), &[json!(1)])]
#[case::stats(json!({"extended_stats": {"field": "f"}}), &[json!(1)])]
#[case::percentiles(json!({"percentiles": {"field": "f"}}), &[json!(1)])]
#[case::deviation(json!({"median_absolute_deviation": {"field": "f"}}), &[json!(1)])]
#[case::weighted(json!({"weighted_avg": {"value": {"field": "f"}, "weight": {"field": "one"}}}), &[])]
#[case::weight(json!({"weighted_avg": {"value": {"field": "one"}, "weight": {"field": "f"}}}), &[])]
#[case::value_or(json!({"weighted_avg": {"value": {"field": "f", "missing": 1}, "weight": {"field": "one"}}}), &[])]
#[case::weight_or(json!({"weighted_avg": {"value": {"field": "one"}, "weight": {"field": "f", "missing": 1}}}), &[])]
#[case::histogram(json!({"histogram": {"field": "f", "interval": 1}}), &[json!(1)])]
#[case::days(json!({"date_histogram": {"field": "f", "calendar_interval": "year"}}), &[json!("2020-01-01")])]
#[case::range(json!({"range": {"field": "f", "ranges": [{"from": 0}]}}), &[json!(1)])]
#[case::dates(json!({"date_range": {"field": "f", "ranges": [{"from": "2000"}]}}), &[json!("2020-01-01")])]
#[case::bounds(json!({"geo_bounds": {"field": "f"}}), &[])]
#[case::centroid(json!({"geo_centroid": {"field": "f"}}), &[])]
#[case::pages(json!({"composite": {"sources": [{"s": {"terms": {"field": "f", "missing_bucket": true}}}]}}), &[])]
#[case::rare(json!({"rare_terms": {"field": "f"}}), &[json!("x"), json!(1)])]
#[case::significant(json!({"significant_terms": {"field": "f", "min_doc_count": 0, "shard_min_doc_count": 0}}), &[])]
#[case::varied(json!({"variable_width_histogram": {"field": "f", "buckets": 3}}), &[])]
#[case::auto_dates(json!({"auto_date_histogram": {"field": "f", "buckets": 3}}), &[json!(1)])]
#[case::ip_range(json!({"ip_range": {"field": "f", "ranges": [{"mask": "7.7.7.7/32"}, {"to": "9.9.9.9"}]}}), &[json!("7.7.7.7")])]
#[case::rings(json!({"geo_distance": {"field": "f", "origin": "1,1", "ranges": [{"to": 1e8}]}}), &[json!("2,2")])]
#[case::tiles(json!({"geotile_grid": {"field": "f"}}), &[])]
#[case::hashes(json!({"geohash_grid": {"field": "f"}}), &[])]
#[case::sampler(json!({"diversified_sampler": {"field": "f", "max_docs_per_value": 1}, "aggs": {"c": {"value_count": {"field": "one"}}}}), &[])]
fn of_a_hidden_field_there_is_nothing(#[case] aggregation: Value, #[case] missing: &[Value]) {
    let (people, hidden) = typed();
    let answer = |field: &str, missing: Option<&Value>| {
        let text = aggregation.to_string();
        let mut asked: Value =
            serde_json::from_str(&text.replace("\"f\"", &format!("\"{field}\""))).unwrap();
        if let Some(missing) = missing {
            let (_, body) = asked.as_object_mut().unwrap().iter_mut().next().unwrap();
            body["missing"] = missing.clone();
        }
        let body = json!({"size": 0, "aggs": {"a": asked}});
        let found = people.search_in("typed", &body, hidden.clone());
        found.aggregations.unwrap()["a"].clone()
    };

    for missing in std::iter::once(None).chain(missing.iter().map(Some)) {
        let nothing = answer("nothing", missing);
        for field in FIELDS {
            assert_eq!(answer(field, missing), nothing, "{field}, {missing:?}");
        }
    }
}

#[rstest]
#[case::long("long")]
#[case::keyword("keyword")]
#[case::date("date")]
#[case::ip("ip")]
#[case::double("double")]
#[case::boolean("boolean")]
fn a_sort_that_names_a_type_shows_nothing(#[case] unmapped: &str) {
    let (people, hidden) = typed();
    let sorts = |field: &str| -> Vec<Value> {
        let body = json!({"sort": [{field: {"unmapped_type": unmapped, "order": "desc"}}, {"_doc": "asc"}]});
        let hits = people.search_in("typed", &body, hidden.clone()).hits;
        hits.iter().map(|hit| hit["sort"].clone()).collect()
    };
    let nothing = sorts("nothing");
    for field in FIELDS {
        assert_eq!(sorts(field), nothing, "{field}");
    }
}

#[rstest]
#[case::factor(json!({"field_value_factor": {"field": "f", "missing": 3}}))]
#[case::seeds(json!({"random_score": {"field": "f", "seed": 1}}))]
fn a_score_tells_nothing(#[case] function: Value) {
    let (people, hidden) = typed();
    let scores = |field: &str| -> Result<Vec<Value>, String> {
        let text = function
            .to_string()
            .replace("\"f\"", &format!("\"{field}\""));
        let function: Value = serde_json::from_str(&text).unwrap();
        let body = json!({"query": {"function_score": {"functions": [function]}}});
        let found = people.try_search_in("typed", &body, hidden.clone());
        let hits = found
            .map_err(|error| format!("{error:?}").replace(&format!("[{field}]"), "[nothing]"))?
            .hits;
        Ok(hits.iter().map(|hit| hit["_score"].clone()).collect())
    };
    let nothing = scores("nothing");
    for field in FIELDS {
        assert_eq!(scores(field), nothing, "{field}");
    }
}
