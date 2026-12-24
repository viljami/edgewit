//! `locale` on date fields and ingest processors: whose names of months, weekdays and day halves a date has, and when
//! the weeks of a year start, as OpenSearch 3.10.1 answers (ADR 0223).
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/date/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{call::ok, transcript::Transcript};

/// How OpenSearch writes the locales it takes, and which it refuses.
#[tokio::test]
async fn tags() {
    let taken = [
        "fr",
        "fr-FR",
        "fr_FR",
        "FR",
        "fr-ca",
        "iw",
        "in-ID",
        "ji",
        "fra",
        "zzz",
        "und",
        "no",
        "",
        "root",
        "ROOT",
        "-",
        "_",
        "fr_",
        "_fi",
        "fr__valencia",
        "ca-ES-valencia",
        "de-CH-1996",
    ];
    let refused = [
        "zz",
        "sh",
        "abcd",
        "f",
        "5",
        "a b",
        " fr",
        "abcdefghi",
        "fr-XX",
        "fr-419",
        "fr-1",
        "fr-FRA",
        "sr-Latn-RS",
        "fr-FR-abcd",
        "fr-FR-ä1234",
        "fr-FR-abcdefghi",
        "sr__#Latn",
        "fr_FR-x",
        "a-b-c-d",
        "zz-ZZ",
        "fr-é",
    ];
    let locale = |tag: &str| json!({"properties": {"d": {"type": "date", "locale": tag}}});
    let mut shown = Vec::new();
    for tag in taken {
        let mut t = Transcript::create("date-locales", &json!({"mappings": locale(tag)})).await;
        let mapping = t.send("GET", "/{index}/_mapping", None).await;
        t.finish().await;
        shown.push(json!([
            tag,
            mapping["{index}"]["mappings"]["properties"]["d"]
        ]));
    }
    let mut t = Transcript::create("date-locales", &json!({})).await;
    for tag in refused.map(locale).into_iter().chain([
        json!({"properties": {"d": {"type": "date", "locale": null}}}),
        json!({"properties": {"d": {"type": "date", "locale": 5}}}),
        json!({"properties": {"d": {"type": "long", "locale": "fr"}}}),
        json!({"dynamic_templates": [{"t": {"match": "d*", "mapping": {"type": "date", "locale": "zz"}}}]}),
    ]) {
        t.send("PUT", "/{index}-refused", Some(&json!({"mappings": tag}).to_string()))
            .await;
    }
    assert_json_snapshot!(json!({"taken": shown, "refused": t.finish().await}));
}

/// The locale of a field does not change.
#[tokio::test]
async fn updates() {
    let mut t = Transcript::create(
        "date-locale-updates",
        &json!({"mappings": {"properties": {
            "fr": {"type": "date", "locale": "fr"},
            "own": {"type": "date", "format": "d MMM", "locale": "fr"},
            "nanos": {"type": "date_nanos", "locale": "fr"},
            "root": {"type": "date"},
        }}}),
    )
    .await;
    for properties in [
        json!({"fr": {"type": "date", "locale": "FR"}}),
        json!({"fr": {"type": "date", "locale": "de"}}),
        json!({"fr": {"type": "date"}}),
        json!({"root": {"type": "date", "locale": "fr"}}),
        json!({"root": {"type": "date", "locale": "root"}}),
        json!({"own": {"type": "date", "locale": "fr"}}),
        json!({"own": {"type": "date", "format": "MMM d", "locale": "de"}}),
        json!({"nanos": {"type": "date_nanos", "locale": "de"}}),
    ] {
        let body = json!({ "properties": properties }).to_string();
        t.send("PUT", "/{index}/_mapping", Some(&body)).await;
    }
    t.send("GET", "/{index}/_mapping", None).await;
    assert_json_snapshot!(t.finish().await);
}

/// The names in documents, queries, `fields` and aggregations.
#[tokio::test]
async fn names() {
    let mut t = Transcript::create(
        "date-locale-names",
        &json!({
            "settings": {"number_of_shards": 1},
            "mappings": {"properties": {
                "d": {"type": "date", "format": "d MMMM yyyy", "locale": "fr"},
                "n": {"type": "date_nanos", "format": "d MMM yyyy", "locale": "de"},
                "plain": {"type": "date", "locale": "es"},
            }},
        }),
    )
    .await;
    for (id, document) in [
        json!({"d": "2 janvier 2024", "n": "2 März 2024", "plain": "2024-01-02T03:04:05Z"}),
        json!({"d": "3 février 2024", "n": "3 Mai 2024", "plain": 1_707_000_000_000_i64}),
        json!({"d": "15 août 2024"}),
        json!({"d": "2 Janvier 2024"}),
        json!({"d": "2 January 2024"}),
        json!({"d": "2 janv. 2024"}),
        json!({"n": "3 mai 2024"}),
        json!({"plain": "2 enero 2024"}),
    ]
    .iter()
    .enumerate()
    {
        let path = format!("/{{index}}/_doc/{id}?refresh=true");
        t.send("PUT", &path, Some(&document.to_string())).await;
    }
    let range = |range: Value| json!({"query": {"range": {"d": range}}, "_source": false});
    let agg = |agg: Value| json!({"size": 0, "aggs": {"a": agg}});
    for body in [
        range(json!({"gte": "3 février 2024", "lt": "15 août 2024"})),
        // A query's own format has the names of the root.
        range(json!({"gte": "3 Feb 2024", "format": "d MMM yyyy"})),
        range(json!({"gte": "3 février 2024", "format": "d MMMM yyyy"})),
        range(json!({"gte": "3 février 2024||/M"})),
        json!({"query": {"term": {"d": "15 août 2024"}}, "_source": false}),
        json!({"query": {"query_string": {"query": "d:[\"3 février 2024\" TO *]"}}, "_source": false}),
        json!({
            "query": {"ids": {"values": ["1"]}},
            "_source": false,
            "fields": ["d", {"field": "plain", "format": "EEEE d MMMM h a"}, {"field": "n", "format": "EEE d MMM"}],
            "docvalue_fields": ["d", "n"],
        }),
        agg(
            json!({"date_histogram": {"field": "d", "calendar_interval": "month", "min_doc_count": 1}}),
        ),
        agg(json!({"date_histogram": {
            "field": "d", "calendar_interval": "month", "min_doc_count": 1, "format": "MMM yyyy",
        }})),
        agg(json!({"max": {"field": "d", "format": "EEEE"}})),
        agg(
            json!({"date_range": {"field": "d", "format": "MMMM yyyy", "ranges": [{"from": "février 2024"}]}}),
        ),
        agg(json!({"date_range": {"field": "d", "ranges": [{"from": "3 février 2024"}]}})),
        agg(json!({"terms": {"field": "d", "include": ["15 août 2024"]}})),
        agg(json!({"min": {"field": "d", "missing": "1 avril 2020"}})),
    ] {
        t.send(
            "POST",
            "/{index}/_search?filter_path=hits.hits,aggregations,error,status",
            Some(&body.to_string()),
        )
        .await;
    }
    assert_json_snapshot!(t.finish().await);
}

/// The weeks of each locale's country, and those of a language alone, which start on Sunday.
#[tokio::test]
async fn weeks() {
    let mut shown = Vec::new();
    for tag in ["root", "zzz", "fr", "fr-FR", "en-US", "ar-EG", "pt-PT"] {
        let field =
            json!({"type": "date", "format": "YYYY-ww-e||YYYY-ww||yyyy-MM-dd", "locale": tag});
        let body =
            json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {"d": field}}});
        let mut t = Transcript::create("date-locale-weeks", &body).await;
        for (id, date) in [
            "2024-01-1",
            "2024-01-7",
            "2020-53-7",
            "2022-53-1",
            "2022-53",
            "2024-02",
            "2024-01-8",
            "2021-01-02",
            "2024-12-29",
            "2023-01-01",
        ]
        .iter()
        .enumerate()
        {
            let path = format!("/{{index}}/_doc/{id}?refresh=true");
            t.send("PUT", &path, Some(&json!({ "d": date }).to_string()))
                .await;
        }
        let search = json!({
            "sort": ["_doc"],
            "docvalue_fields": [{"field": "d", "format": "yyyy-MM-dd = YYYY 'W'w ww e E"}],
        });
        let found = t
            .send("POST", "/{index}/_search", Some(&search.to_string()))
            .await;
        t.finish().await;
        let mut dates: Vec<Value> = found["hits"]["hits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| json!([hit["_source"]["d"], hit["fields"]["d"][0]]))
            .collect();
        dates.sort_by_key(Value::to_string);
        shown.push(json!({ tag: dates }));
    }
    assert_json_snapshot!(shown);
}

/// What `processor` makes of each of `texts`: the date it writes, or its reason not to.
async fn simulated(name: &str, options: Value, texts: &[&str]) -> Value {
    let mut options = options;
    options["field"] = json!("t");
    let docs: Vec<Value> = texts
        .iter()
        .map(|text| json!({"_source": {"t": text}}))
        .collect();
    let body = json!({"pipeline": {"processors": [{name: options}]}, "docs": docs});
    let answer = ok(
        "POST",
        "/_ingest/pipeline/_simulate",
        Some(&body.to_string()),
    )
    .await;
    let docs = answer["docs"].as_array().unwrap().iter().map(|doc| {
        let written = match name {
            "date" => &doc["doc"]["_source"]["@timestamp"],
            _ => &doc["doc"]["_index"],
        };
        match written {
            Value::Null => doc["error"]["reason"].clone(),
            written => written.clone(),
        }
    });
    docs.collect()
}

#[tokio::test]
async fn ingest_reads_dates_with_the_names_of_a_locale() {
    let dates = [
        "2 Feb 2024",
        "2 February 2024",
        "2 february 2024",
        "2 février 2024",
        "2 Februar 2024",
    ];
    let mut answers = Vec::new();
    for locale in [
        json!(null),
        json!("en"),
        json!("fr-FR"),
        json!("de_AT"),
        json!("root"),
        json!("zz"),
        json!("{{t}}"),
        json!(""),
    ] {
        let options = json!({"formats": ["d MMMM yyyy"], "output_format": "EEEE d MMMM yyyy a", "locale": locale});
        answers.push(json!([locale, simulated("date", options, &dates).await]));
    }
    for locale in [
        json!(null),
        json!("en-GB"),
        json!("fr"),
        json!("FR-ZZ"),
        json!("zz"),
        json!("root"),
        json!("de-DE-1996"),
    ] {
        let options = json!({
            "date_formats": ["d MMMM yyyy"], "date_rounding": "M", "index_name_format": "MMMM-yyyy", "locale": locale,
        });
        answers.push(json!([
            locale,
            simulated("date_index_name", options, &dates).await
        ]));
    }
    assert_json_snapshot!(answers);
}

/// Any format of a date field is one of the processors' too, and an offset in the text stays unless they write UTC.
#[tokio::test]
async fn ingest_reads_the_formats_of_a_date_field() {
    let mut answers = Vec::new();
    for (format, text) in [
        ("strict_date", "2024-02-03"),
        ("basic_date", "20240203"),
        ("strict_week_date", "2024-W05-2"),
        ("ordinal_date", "2024-034"),
        ("strict_date_time", "2024-02-03T04:05:06.123456+02:00"),
        ("strict_date_time", "2024-02-03"),
        ("dateOptionalTime", "2024-02-03T04:05"),
        ("yyyy-MM-dd||dd.MM.yyyy", "03.02.2024"),
        ("YYYY-ww-e", "2024-01-1"),
        ("d.M.yyyy h:mm a", "3.2.2024 1:30 pm"),
        ("d.M.yyyy H:mm Z", "3.2.2024 1:30 -0500"),
        ("ISO8601", "2024-02-03T04:05:06.123456+02:00"),
        ("ISO8601", "2024-02-03T04:05:06.123456Z"),
        ("ISO8601", "2024-02"),
    ] {
        for zone in ["UTC", "Europe/Helsinki"] {
            let options = json!({
                "formats": [format],
                "timezone": zone,
                "output_format": "yyyy-MM-dd'T'HH:mm:ss.SSSSSSXXX",
            });
            let date = simulated("date", options, &[text]).await;
            let options = json!({"date_formats": [format], "date_rounding": "d", "timezone": zone});
            let index = simulated("date_index_name", options, &[text]).await;
            answers.push(json!([format, text, zone, date[0], index[0]]));
        }
    }
    for output in [
        "strict_date",
        "epoch_millis",
        "yyyy||MM",
        "YYYY-ww-e",
        "MMMM EEEE",
    ] {
        let options = json!({"formats": ["ISO8601"], "output_format": output});
        let date = simulated("date", options, &["2024-02-03T04:05:06Z"]).await;
        answers.push(json!([output, date[0]]));
    }
    assert_json_snapshot!(answers);
}

/// A date without a year is one of this year, in the processor's zone whatever its offset.
#[tokio::test]
async fn ingest_reads_dates_without_a_year() {
    let this_year = simulated(
        "date",
        json!({"formats": ["MMM"], "output_format": "yyyy"}),
        &["Jan"],
    )
    .await;
    let this_year = this_year[0].as_str().unwrap();
    let mut answers = Vec::new();
    for (format, text) in [
        ("MMM d HH:mm:ss", "Mar 3 04:05:06"),
        ("MMM d HH:mm Z", "Mar 3 04:05 -0500"),
        ("MMM d", "Feb 31"),
        ("MMM d", "Apr 32"),
        ("d", "31"),
        ("HH:mm", "10:11"),
        ("h a", "3 PM"),
        ("DDD", "060"),
        ("YYYY", "2020"),
        ("YYYY-ww", "2020-05"),
        ("YYYY MMM", "2020 Mar"),
        ("hour_minute_second", "04:05:06"),
    ] {
        for zone in ["UTC", "Europe/Helsinki"] {
            let options = json!({"formats": [format], "timezone": zone});
            let date = simulated("date", options, &[text]).await;
            let date = date[0].as_str().unwrap().replace(this_year, "{year}");
            // The last day of February is that of this year.
            answers.push(json!([format, text, zone, date.replace("02-29", "02-28")]));
        }
    }
    assert_json_snapshot!(answers);
}
