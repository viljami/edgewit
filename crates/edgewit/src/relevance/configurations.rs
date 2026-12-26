//! Search configurations: how an experiment searches.

use serde_json::json;

use super::{Answer, Ask, LONGEST, new_id, refused, store::Kind, store::timestamp};
use crate::{error::OpenSearchError, render};

/// Handles `PUT /_plugins/_search_relevance/search_configurations`: keeps the `query`, a search as text, for an `index`.
///
/// # Errors
///
/// 400 for one that cannot be used.
#[utoipa::path(
    put,
    path = "/_plugins/_search_relevance/search_configurations",
    responses(
        (status = 200, description = "The `search_configuration_id`."),
        (status = 400, description = "It cannot be used.")
    )
)]
pub async fn create(ask: &Ask) -> Answer {
    let pretty = ask.checked()?;
    let given = ask.read()?;
    let (name, description) = given.named(LONGEST)?;
    let (index, query) = (given.text("index")?, given.text("query")?);
    let pipeline = given.text("searchPipeline")?.unwrap_or_default();
    let known = index.filter(|index| ask.state.engine.catalog().get(index).is_some());
    let Some(index) = known else {
        let index = index.unwrap_or("null");
        return Err(refused(
            400,
            format!("Index [{index}] does not exist in the cluster"),
        ));
    };
    let Some(query) = query else {
        return Err(refused(400, "query is required"));
    };
    let id = new_id()?;
    let configuration = json!({
        "id": id, "name": name, "timestamp": timestamp(), "index": index, "query": query,
        "searchPipeline": pipeline, "description": description,
    });
    let written = ask
        .access()?
        .put(Kind::Configurations, &configuration)
        .await;
    written.map_err(OpenSearchError::from)?;
    let answer = json!({"search_configuration_id": id, "search_configuration_result": "CREATED"});
    Ok(render::json(&answer, pretty))
}
