//! Whether a detector can watch what it says: its indices, their fields, and what its features find there.

use edgewit_core::{catalog::parts, engine::Engine, fields, mapping::FieldType, search::request};
use edgewit_detector::{
    Refusal,
    definition::{Definition, Purpose},
    row, search,
};
use edgewit_security::user::User;
use serde_json::{Value, json};

use super::access::Access;
use crate::{error::OpenSearchError, node::Node, security::on_behalf};

/// What the user of a detector has to be allowed on its indices, and on an index of its own for the results.
const SEARCH: &str = "indices:data/read/search";
const WRITE: &str = "indices:data/write/index";

/// The error of an index that is not there.
pub(super) const NO_INDEX: &str = "index_not_found_exception";

/// Checks that `user` may search what `detector` watches, and write where it writes.
///
/// # Errors
///
/// 403 when not.
pub(super) fn authorized(
    node: &Node,
    user: Option<&User>,
    detector: &Definition,
) -> Result<(), OpenSearchError> {
    let (Some(user), Some(layer)) = (user, node.forwarder.security.get()) else {
        return Ok(());
    };
    for index in &detector.indices {
        on_behalf::allowed(layer, user.clone(), SEARCH, index)?;
    }
    if let Some(index) = &detector.result_index {
        on_behalf::allowed(layer, user.clone(), WRITE, index)?;
    }
    Ok(())
}

/// Checks the queries of `detector`, its indices and their fields.
///
/// # Errors
///
/// What is wrong first.
pub(super) fn check(engine: &Engine, detector: &Definition) -> Result<(), Refusal> {
    readable(&json!({"query": detector.filter})).map_err(|reason| {
        Refusal::issue(
            "filter_query",
            format!("Custom query error in data filter: {reason}"),
        )
    })?;
    for feature in &detector.features {
        readable(&json!({"aggregations": feature.aggregation})).map_err(|reason| {
            Refusal::issue(
                "feature_attributes",
                format!("Custom query error: {reason}"),
            )
        })?;
    }
    let catalog = engine.catalog();
    let asked = detector.indices.join(",");
    for part in parts(&asked).filter(|part| !part.text.contains('*')) {
        let found = catalog.resolve(part.text).unwrap_or_default();
        if found.is_empty() {
            return Err(no_index(part.text));
        }
    }
    let names = catalog.resolve(&asked).unwrap_or_default();
    if names.is_empty() {
        return Err(match detector.purpose {
            Purpose::Detect => no_index(&asked),
            Purpose::Forecast => unmapped(detector, "index mapping"),
        });
    }
    let indices: Vec<_> = names.iter().filter_map(|name| catalog.get(name)).collect();
    let field = |name: &str| {
        let mut found = indices
            .iter()
            .map(|index| fields::lookup(&index.mappings, name));
        // Every index has to have it, and the first says what it is.
        let first = found.next().flatten();
        first.filter(|_| found.all(|found| found.is_some()))
    };
    let shown = detector.indices.join(", ");
    let time = &detector.time_field;
    let wrong = match field(time) {
        Some(FieldType::Date(_) | FieldType::DateNanos(_)) => None,
        Some(_) => Some(format!("Timestamp field: ({time}) must be of type date")),
        None => return Err(unmapped(detector, &format!("the ({shown}) index mapping"))),
    };
    if let Some(wrong) = wrong {
        return Err(bad_time(detector, &wrong));
    }
    for category in &detector.categories {
        let wrong = match field(category) {
            Some(FieldType::Keyword | FieldType::Ip) => continue,
            Some(_) => format!("Categorical field {category} must be of type keyword or ip."),
            None => format!("Can't find the categorical field {category} in index [{shown}]"),
        };
        return Err(detector.purpose.unfit("category_field", wrong));
    }
    Ok(())
}

/// The refusal of a time field that is not in `mapping`.
fn unmapped(detector: &Definition, mapping: &str) -> Refusal {
    let time = &detector.time_field;
    bad_time(
        detector,
        &format!("Timestamp field: ({time}) is not found in {mapping}"),
    )
}

fn bad_time(detector: &Definition, wrong: &str) -> Refusal {
    let name = &detector.name;
    let reason = format!("Validation failed for timefield of {name},  Exceptions: [{wrong}]");
    detector.purpose.unfit("time_field", reason)
}

/// Why the search `body` cannot be read.
fn readable(body: &Value) -> Result<(), String> {
    let node = request::body(body.to_string().as_bytes());
    let read = node.and_then(|node| request::search(node.as_ref(), None, None).map(|_| ()));
    read.map_err(|err| OpenSearchError::from(err).reason().to_owned())
}

fn no_index(name: &str) -> Refusal {
    Refusal {
        status: 404,
        kind: NO_INDEX,
        reason: format!("no such index [{name}]"),
        issue: Some("indices"),
    }
}

/// Checks that there are documents, and that the features can look at them.
///
/// # Errors
///
/// They cannot, or a search failed.
pub(super) async fn documents(
    access: &Access,
    detector: &Definition,
) -> Result<(), OpenSearchError> {
    let name = &detector.name;
    if detector.purpose == Purpose::Forecast {
        return Ok(of_forecaster(access, detector).await??);
    }
    let empty = empty_features(access, detector).await?;
    if empty.is_empty() {
        return Ok(());
    }
    let reason = format!(
        "Validation failed for feature(s) of detector {name} Exceptions: [Feature has an invalid query returning \
         empty aggregated data: {}]",
        empty.join(", ")
    );
    Err(Refusal::status(400, reason).into())
}

/// [`documents`] for a forecaster: a feature may find nothing, but not fail. What is wrong is inside, and a failed
/// search outside.
pub(super) async fn of_forecaster(
    access: &Access,
    detector: &Definition,
) -> Result<Result<(), Refusal>, OpenSearchError> {
    let whole = json!({"size": 0, "track_total_hits": 1, "query": {"match_all": {}}});
    let found = access.search(detector, &whole).await?;
    if found["hits"]["total"]["value"] == 0 {
        // OpenSearch does not name them.
        let reason = "Can't create forecasters as no document is found in the indices: ";
        return Ok(Err(Refusal {
            issue: Some("indices"),
            ..Refusal::bad(reason)
        }));
    }
    if let Some(feature) = detector.enabled().first()
        && let Err(failed) = access.search(detector, &search::everything(detector)).await
    {
        tracing::debug!("the feature [{}] fails: {}", feature.name, failed.reason);
        let reason = format!(
            "Validation failed for feature(s) of forecaster {} Exceptions: [Feature has an invalid query causing \
             a runtime exception: {}]",
            detector.name, feature.name
        );
        return Ok(Err(detector.purpose.unfit("feature_attributes", reason)));
    }
    Ok(Ok(()))
}

/// The names of the features of `detector` that find nothing in all documents.
///
/// # Errors
///
/// The search failed.
pub(super) async fn empty_features(
    access: &Access,
    detector: &Definition,
) -> Result<Vec<String>, OpenSearchError> {
    let features = detector.enabled();
    if features.is_empty() {
        return Ok(Vec::new());
    }
    let answer = access.search(detector, &search::everything(detector)).await;
    let answer = answer.map_err(|failed| Refusal {
        status: failed.status,
        ..Refusal::issue(
            "feature_attributes",
            format!("Custom query error: {}", failed.reason),
        )
    })?;
    let found = |id: &str| row::number(&answer["aggregations"][id]).is_some();
    let empty = features
        .into_iter()
        .filter(|feature| !feature.id.as_deref().is_some_and(found));
    Ok(empty.map(|feature| feature.name.clone()).collect())
}
