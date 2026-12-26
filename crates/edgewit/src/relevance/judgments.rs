//! Judgments: how relevant documents are to queries. People bring them along, or they are counted from what users
//! clicked.

use axum::{http::Method, response::Response};
use edgewit_core::date_format;
use edgewit_relevance::{clicks::Clicks, judgments, rated};
use serde_json::{Value, json};

use super::{
    Answer, Ask, Given, LONGEST, models,
    models::Rating,
    new_id, plain, refused,
    stats::Event,
    store::{Access, Kind, has_fields, timestamp},
    wrong,
};
use crate::{error::OpenSearchError, internal::Failed, render, sm_jobs::encode, ubi};

/// What counts clicks: "clicks over expected clicks".
const COEC: &str = "coec";

/// How many events are read at once.
const PAGE: usize = 1000;

/// What an index of events has.
const FIELDS: [&str; 3] = [
    "query_id",
    "action_name",
    "event_attributes.object.object_id",
];

/// Handles `PUT /_plugins/_search_relevance/judgments`: keeps the ratings in the body, or those that clicks give, which
/// are counted in the background.
///
/// # Errors
///
/// 400 for a judgment that cannot be used. Ratings that cannot be used give the judgment the status `ERROR`.
#[utoipa::path(
    put,
    path = "/_plugins/_search_relevance/judgments",
    responses(
        (status = 200, description = "The `judgment_id`."),
        (status = 400, description = "It cannot be used.")
    )
)]
pub async fn create(ask: &Ask) -> Answer {
    let pretty = ask.checked()?;
    let given = ask.read()?;
    let (name, _) = given.named(LONGEST)?;
    let id = new_id()?;
    let kind = given.value("type").as_str().unwrap_or_default();
    let mut judgment = json!({
        "id": id, "timestamp": timestamp(), "name": name, "type": kind, "status": "PROCESSING", "metadata": {},
        "judgmentRatings": [],
    });
    let access = ask.access()?;
    let counts = &ask.state.node.relevance;
    match kind {
        "IMPORT_JUDGMENT" => {
            counts.add(Event::Imported);
            let done = done(judgments::imported(given.value("judgmentRatings")));
            merge(&mut judgment, done);
            keep(&access, &judgment).await?;
        }
        "UBI_JUDGMENT" => {
            judgment["metadata"] = asked(ask, &given)?;
            keep(&access, &judgment).await?;
            counts.add(Event::FromClicks);
            tokio::spawn(count(access, judgment));
        }
        "LLM_JUDGMENT" => {
            judgment["metadata"] = models::asked(&access, &given).await?;
            keep(&access, &judgment).await?;
            counts.add(Event::FromModel);
            tokio::spawn(rate(access, judgment));
        }
        _ => return Err(wrong("Invalid or missing judgment type")),
    }
    Ok(render::json(&json!({"judgment_id": id}), pretty))
}

async fn keep(access: &Access, judgment: &Value) -> Result<(), Response> {
    let written = access.put(Kind::Judgments, judgment).await;
    Ok(written.map_err(OpenSearchError::from)?)
}

/// What changes in a judgment when its ratings are there, or when there will be none.
fn done(ratings: Result<Vec<Value>, String>) -> Value {
    match ratings {
        Ok(ratings) => json!({"status": "COMPLETED", "judgmentRatings": ratings}),
        Err(why) => json!({"status": "ERROR", "metadata": {"error": why}}),
    }
}

fn merge(judgment: &mut Value, changed: Value) {
    if let (Some(judgment), Value::Object(changed)) = (judgment.as_object_mut(), changed) {
        judgment.extend(changed);
    }
}

/// Which events are counted, as the document of the judgment has it.
fn asked(ask: &Ask, given: &Given) -> Result<Value, Response> {
    let model = given.text("clickModel")?.unwrap_or("null");
    let most = given.number("maxRank")?;
    let most = most.ok_or_else(|| wrong("maxRank is required for UBI_JUDGMENT"))?;
    let mut dates = Vec::new();
    for (name, what) in [("startDate", "start"), ("endDate", "end")] {
        let date = given.text(name)?.unwrap_or_default();
        if !date.is_empty() && !date_format::parses("yyyy-MM-dd", &json!(date)) {
            return Err(plain(
                400,
                &format!(
                    "Invalid {what} date format: failed to parse date field [{date}] with format [yyyy-MM-dd]"
                ),
            ));
        }
        dates.push(date);
    }
    let named = given
        .text("ubiEventsIndex")?
        .filter(|index| !index.is_empty());
    let index = named.unwrap_or(ubi::EVENTS);
    if !has_fields(&ask.state.engine, index, &FIELDS) {
        let fields = FIELDS.join(", ");
        return Err(refused(
            400,
            if named.is_some() {
                format!(
                    "The UBI events index [{index}] set by the 'ubiEventsIndex' parameter does not exist or is missing required UBI event fields ({fields}). Ingest UBI events data into it, or set the 'ubiEventsIndex' parameter to an existing UBI events index."
                )
            } else {
                format!(
                    "No 'ubiEventsIndex' parameter was provided and the default UBI events index [{index}] does not exist or is missing required UBI event fields ({fields}). Ingest UBI events data into [{index}], or set the 'ubiEventsIndex' parameter to an existing UBI events index."
                )
            },
        ));
    }
    Ok(json!({
        "clickModel": model, "maxRank": most, "startDate": dates[0], "endDate": dates[1], "ubiEventsIndex": index,
    }))
}

/// Counts the events for `judgment` and keeps its ratings.
async fn count(access: Access, judgment: Value) {
    let asked = &judgment["metadata"];
    let model = asked["clickModel"].as_str().unwrap_or_default();
    let ratings = if model.eq_ignore_ascii_case(COEC) {
        let counted = clicks(&access, asked).await;
        counted
            .map(|clicks| clicks.ratings())
            .map_err(|failed| failed.reason)
    } else {
        Err(format!("Unsupported click model: {model}"))
    };
    end(&access, &judgment, &done(ratings)).await;
}

/// Has a language model rate for `judgment` and keeps its ratings.
async fn rate(access: Access, judgment: Value) {
    let mut metadata = judgment["metadata"].clone();
    let ratings = async {
        let rating = Rating::of(access.clone(), metadata.clone()).await?;
        rating.all().await
    };
    let ratings = ratings.await;
    let counted = ratings.as_ref().map(|queries| {
        rated::sum_up(&mut metadata, queries);
        metadata
    });
    let mut done = done(ratings.clone());
    if let Ok(metadata) = counted {
        done["metadata"] = metadata;
    }
    end(&access, &judgment, &done).await;
}

/// Keeps what changed in `judgment` at the end.
async fn end(access: &Access, judgment: &Value, done: &Value) {
    let id = judgment["id"].as_str().unwrap_or_default();
    if let Err(failed) = access.change(Kind::Judgments, id, done).await {
        tracing::warn!("cannot keep the judgment [{id}]: {}", failed.reason);
    }
}

/// The events that a judgment `asked` for, which its user has to be allowed to read.
async fn clicks(access: &Access, asked: &Value) -> Result<Clicks, Failed> {
    let most = asked["maxRank"].as_i64().unwrap_or_default();
    let mut filter = vec![json!({"range": {"event_attributes.position.ordinal": {"lte": most}}})];
    let mut days = json!({"format": "yyyy-MM-dd"});
    for (name, bound) in [("startDate", "gte"), ("endDate", "lte")] {
        if asked[name] != "" {
            days[bound] = asked[name].clone();
        }
    }
    filter.push(json!({"range": {"timestamp": days}}));
    let index = encode(asked["ubiEventsIndex"].as_str().unwrap_or_default());
    let search = json!({
        "size": PAGE, "sort": ["_doc"], "query": {"bool": {"filter": filter}},
        "_source": [
            "action_name", "user_query", "event_attributes.object.object_id", "event_attributes.position.ordinal"
        ],
    });
    let mut clicks = Clicks::new(most);
    let path = format!("/{index}/_search?scroll=1m");
    let mut page = access.ask(Method::POST, &path, &search).await?;
    loop {
        let next = json!({"scroll_id": page["_scroll_id"]});
        let events = page["hits"]["hits"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        if events.is_empty() {
            // It would end on its own a little later.
            let _ = access.ask(Method::DELETE, "/_search/scroll", &next).await;
            return Ok(clicks);
        }
        for event in events {
            clicks.count(&event["_source"]);
        }
        let next = json!({"scroll": "1m", "scroll_id": next["scroll_id"]});
        page = access.ask(Method::POST, "/_search/scroll", &next).await?;
    }
}
