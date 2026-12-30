//! Scripts in the language `expression`, as OpenSearch 3.10.1 runs them. ADR 0499 has what Edgewit answers otherwise.
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/index/>

use insta::assert_snapshot;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, unique_name},
    script_searches::searched,
    script_updates::line,
};

fn formula(source: &str) -> Value {
    json!({"source": source, "lang": "expression"})
}

/// A search named after `what` it looks at.
fn named(what: &str, mut body: Value) -> (String, Value) {
    body["_source"] = json!(false);
    (what.to_owned(), body)
}

/// Several numbers go into one script, as OpenSearch compiles no more than 75 for a use in five minutes.
#[tokio::test]
async fn formulas_read_the_fields_of_a_document() {
    let numbers = "doc['n'] + 100 * doc['n'].max() + 1e4 * doc['n'].length + 1e6 * doc['n'].sum() + 1e9 * doc['n'].empty";
    let days = "doc['dt'].date.year * 1e8 + doc['dt'].date.monthOfYear * 1e6 + doc['dt'].getDayOfMonth() * 1e4 + doc['dt'].getHourOfDay() * 100 + doc['dt'].getMinutes()";
    let weeks = "doc['dt'].date.weekyear * 1e6 + doc['dt'].date.weekOfWeekyear * 1e4 + doc['dt'].date.dayOfWeek * 1000 + doc['dt'].date.dayOfYear";
    let of_day = "doc['dt'].date.millisOfDay * 1e5 + doc['dt'].date.secondOfDay";
    let eras = "doc['dt'].date.centuryOfEra * 1e6 + doc['dt'].date.yearOfCentury * 1e4 + doc['dt'].date.era * 1000 + doc['dt'].getMonth()";
    let place = "doc['g'].lat + 1000 * doc['g'].getLon() + 1e6 * doc['g'].empty";
    let fields = [
        ("numbers", numbers),
        ("middle", "doc['n'].median() * 1000 + doc[\"n\"].avg()"),
        (
            "kinds",
            "doc['d'] + doc['f'] + doc['hf'] + doc['sf'] + doc['b'] + doc['al'].min()",
        ),
        ("large", "doc['ul']"),
        ("moments", "doc['dt'] + doc['dn'] / 1e15"),
        ("days", days),
        ("weeks", weeks),
        ("of_day", of_day),
        ("eras", eras),
        ("place", place),
        ("objects", "doc['ne.x'].size()"),
    ];
    let fields = fields.map(|(name, source)| (name.to_owned(), json!({"script": formula(source)})));
    let fields: serde_json::Map<String, Value> = fields.into_iter().collect();
    let all = json!({"script_fields": fields, "sort": [{"_id": "asc"}]});
    let far = "haversin(60.17, 24.94, doc['g'].lat + 1, doc['g'].lon) - haversinMeters(60.17, 24.94, 0, 0) / 1000";
    let params = json!({"source": "k * doc['n'] + a.b", "lang": "expression", "params": {"k": 2.5, "a.b": 1}});
    let first = json!({"ids": {"values": ["1"]}});
    let shown = searched(
        "expressions-read",
        vec![
            named("every document", all),
            named(
                "distances",
                json!({"query": first, "script_fields": {"a": {"script": formula(far)}}}),
            ),
            named(
                "params",
                json!({"query": first, "script_fields": {"a": {"script": params}}}),
            ),
        ],
    )
    .await;
    assert_snapshot!("fields_of_formulas", shown);
}

#[tokio::test]
async fn formulas_find_score_and_sort() {
    let script = |source: &str| json!({"script": {"script": formula(source)}});
    let all = json!({"match_all": {"boost": 2}});
    let score = |source: &str| json!({"script_score": {"query": all, "script": formula(source)}});
    let function = json!({"function_score": {"query": all, "script_score": {"script": formula("_score + doc['i']")}}});
    let sort = |source: &str| json!({"_script": {"type": "number", "order": "desc", "script": formula(source)}});
    let ids = json!({"_id": "asc"});
    let needed = |source: &str| {
        let script = formula(source);
        json!({"query": {"terms_set": {"k": {"terms": ["a", "b", "z"], "minimum_should_match_script": script}}}})
    };
    let objects = json!({"nested": {"path": "ne", "score_mode": "sum", "query": {
        "function_score": {"script_score": {"script": formula("doc['ne.x'] * 10 + doc['n']")}}
    }}});
    let in_objects = json!({"_script": {
        "type": "number", "mode": "sum", "nested": {"path": "ne"}, "script": formula("doc['ne.x'] + 1"),
    }});
    let shown = searched(
        "expressions-use",
        vec![
            named(
                "a filter",
                json!({"query": script("doc['n'] > 1 && doc['b']"), "sort": [{"_id": "asc"}]}),
            ),
            named(
                "yes to all but 0",
                json!({"query": script("doc['n'] - 3"), "sort": [{"_id": "asc"}]}),
            ),
            named(
                "no number is a yes",
                json!({"query": script("0 / 0 + _score + _value"), "sort": [{"_id": "asc"}]}),
            ),
            named("a score", json!({"query": score("_score * abs(doc['n'])")})),
            named("a function's score", json!({"query": function})),
            named(
                "a sort without scores",
                json!({"query": all, "sort": [sort("doc['n'] + _score"), ids]}),
            ),
            named("a sort by objects", json!({"sort": [in_objects, ids]})),
            named("objects", json!({"query": objects})),
            named("as many terms as a field says", needed("doc['n'] - 7")),
            named("as many terms as asked for", needed("num_terms - 1.5")),
        ],
    )
    .await;
    assert_snapshot!("searches_with_formulas", shown);
}

#[tokio::test]
async fn formulas_give_the_values_of_aggregations() {
    let of = |kind: &str, body: Value| json!({"size": 0, "aggs": {"a": {kind: body}}});
    let twice = formula("_value * 2");
    let own = formula("doc['n'] + _score");
    let shown = [
        // OpenSearch reckons a script once a document, with its first value.
        (
            "stats of a field",
            of("stats", json!({"field": "n", "script": twice})),
        ),
        (
            "terms of a field",
            of("terms", json!({"field": "n", "script": twice})),
        ),
        (
            "terms",
            of("terms", json!({"script": own, "order": {"_key": "asc"}})),
        ),
        (
            "whole terms",
            of(
                "terms",
                json!({"script": own, "value_type": "long", "order": {"_key": "asc"}}),
            ),
        ),
        ("sum", of("sum", json!({"script": own}))),
        (
            "range",
            of(
                "range",
                json!({"script": own, "ranges": [{"to": 3}, {"from": 3}]}),
            ),
        ),
        (
            "a missing value",
            of("sum", json!({"field": "d", "missing": 10, "script": twice})),
        ),
        ("objects", of("nested", json!({"path": "ne"}))),
    ];
    let mut shown: Vec<_> = shown
        .into_iter()
        .map(|(name, body)| named(name, body))
        .collect();
    let last = shown.len() - 1;
    shown[last].1["aggs"]["a"]["aggs"] =
        json!({"s": {"sum": {"script": formula("doc['ne.x'] * 2")}}});
    assert_snapshot!(
        "aggregations_with_formulas",
        aggregated("expressions-aggs", shown).await
    );
}

/// What the aggregations of each of `searches` give.
async fn aggregated(prefix: &str, searches: Vec<(String, Value)>) -> String {
    let index = crate::script_searches::index(prefix).await;
    let mut shown = Vec::new();
    for (name, body) in searches {
        let path = format!("/{index}/_search");
        let (_, answer) = call("POST", &path, Some(&body.to_string())).await;
        shown.push(format!("{name}\n  {}", answer["aggregations"]["a"]));
    }
    delete_index_quietly(&index).await;
    shown.join("\n")
}

/// Each use of scripts tells of some, as OpenSearch compiles no more than 75 for one in five minutes.
#[tokio::test]
async fn what_is_wrong_with_a_formula_is_told_with_its_place() {
    let field = |source: &str| {
        (
            source.to_owned(),
            json!({"script_fields": {"a": {"script": formula(source)}}}),
        )
    };
    let filter = |source: &str| {
        (
            source.to_owned(),
            json!({"query": {"script": {"script": formula(source)}}}),
        )
    };
    let sort = |source: &str| {
        let script = json!({"_script": {"type": "number", "script": formula(source)}});
        (source.to_owned(), json!({"sort": [script]}))
    };
    let terms = |source: &str| {
        let script = json!({"terms": ["a"], "minimum_should_match_script": formula(source)});
        (
            source.to_owned(),
            json!({"query": {"terms_set": {"k": script}}}),
        )
    };
    let param = json!({"source": "k", "lang": "expression", "params": {"k": "1"}});
    let text = json!({"_script": {"type": "string", "script": formula("1")}});
    let shown = searched(
        "expressions-wrong",
        vec![
            field("1 +"),
            filter("var x = 1"),
            sort("doc[ 'n']"),
            terms("max(1)"),
            field("sum(1, 2)"),
            sort("0xFFFFFFFFFFFFFFFFF"),
            filter("zz + 1"),
            sort("doc.n"),
            terms("doc['zz']"),
            field("doc['k'].value"),
            filter("doc['t']"),
            sort("doc['nd']"),
            terms("doc['n'].foo"),
            field("doc['n'].foo()"),
            filter("doc['dt'].date.foo"),
            sort("doc['g']"),
            terms("doc['n'].value.x"),
            field("doc['n'][1]"),
            sort("_value"),
            (
                "a param".to_owned(),
                json!({"script_fields": {"a": {"script": param}}}),
            ),
            ("a sort by texts".to_owned(), json!({"sort": [text]})),
        ],
    )
    .await;
    assert_snapshot!("wrong_formulas", shown);
}

#[tokio::test]
async fn a_stored_formula_is_read_for_its_use() {
    let id = unique_name("expressions-stored");
    let mut shown = Vec::new();
    for (context, source) in [
        ("/field", "1 +"),
        ("/field", "abs(doc['n'])"),
        ("/update", "1"),
        ("", "1 +"),
    ] {
        let body = json!({"script": formula(source)});
        let answer = call(
            "PUT",
            &format!("/_scripts/{id}{context}"),
            Some(&body.to_string()),
        )
        .await;
        shown.push(format!(
            "{context} {source}\n  {}",
            line(answer).replace(&id, "ID")
        ));
    }
    call("DELETE", &format!("/_scripts/{id}"), None).await;
    assert_snapshot!("stored_formulas", shown.join("\n"));
}
