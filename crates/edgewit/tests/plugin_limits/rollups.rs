//! `plugins.rollup.*`.

use serde_json::{Value, json};

use crate::{App, alone};

const REWRITES: &str = "plugins.rollup.search.enabled";
const ALL_JOBS: &str = "plugins.rollup.search.search_all_jobs";

/// Twelve sales, rolled up by the jobs `a` and `b` into one index.
async fn rolled_up(app: &App) {
    let mappings = json!({"mappings": {"properties": {
        "at": {"type": "date"}, "shop": {"type": "keyword"}, "price": {"type": "long"},
    }}});
    app.ok("PUT /sales", Some(mappings)).await;
    for sale in 0..12_i64 {
        let document =
            json!({"at": sale * 3_600_000, "shop": format!("s{}", sale % 2), "price": sale});
        app.ok(
            &format!("PUT /sales/_doc/{sale}?refresh=true"),
            Some(document),
        )
        .await;
    }
    for id in ["a", "b"] {
        let job = json!({"rollup": {
            "source_index": "sales", "target_index": "sums", "description": "", "continuous": false,
            "schedule": {"interval": {"period": 1, "unit": "Minutes", "start_time": 0}}, "page_size": 100,
            "dimensions": [{"date_histogram": {"source_field": "at", "fixed_interval": "1h"}},
                {"terms": {"source_field": "shop"}}],
            "metrics": [{"source_field": "price", "metrics": [{"sum": {}}]}],
        }});
        app.ok(&format!("PUT /_plugins/_rollup/jobs/{id}"), Some(job))
            .await;
        // A search reads the jobs of an index only when it knows them, so they run one after the other.
        let now = edgewit_core::search::now() + 3_600_000;
        tokio::task::block_in_place(|| app.engine.run_rollups(now));
    }
    app.ok("POST /sums/_refresh", None).await;
}

async fn sum(app: &App) -> Value {
    let body = json!({"size": 0, "query": {"match_all": {}}, "aggs": {"all": {"sum": {"field": "price"}}}});
    let found = app.ok("POST /sums/_search", Some(body)).await;
    found["aggregations"]["all"]["value"].clone()
}

/// Two jobs have summed up the same sales, so all of them together count each sale twice.
#[tokio::test(flavor = "multi_thread")]
async fn a_search_reads_one_job_all_jobs_or_the_documents_as_they_are() {
    let app = alone(json!({})).await;
    rolled_up(&app).await;
    assert_eq!(sum(&app).await, 66.0);
    app.set(json!({ALL_JOBS: true})).await;
    assert_eq!(sum(&app).await, 132.0);
    app.set(json!({ALL_JOBS: null, REWRITES: false})).await;
    assert_eq!(sum(&app).await, json!(0.0));
}
