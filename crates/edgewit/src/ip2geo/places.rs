//! What the processors `ip2geo` ask: the places of addresses, by the name of a datasource.

use super::database::State;
use edgewit_core::{
    error::{ErrorKind, IndexError},
    ingest::models::Request,
    search::now,
};
use serde_json::Value;

use super::store::Sources;
use crate::{error::OpenSearchError, internal::Failed, node::Node};

/// What the datasource that `request` names knows of each address: an object, `null` when it knows nothing, or `false`
/// when its database is too old.
///
/// # Errors
///
/// The datasource is not there, or has no database.
pub(crate) async fn places(node: &Node, request: &Request) -> Result<Vec<Value>, IndexError> {
    let failed = |failed: Failed| IndexError::from(OpenSearchError::from(failed));
    let unusable = |why: String| IndexError::of(ErrorKind::IllegalStateException, why);
    let sources = Sources::of(node).map_err(failed)?;
    let mut last = None;
    loop {
        let kept = sources.one(&request.model).await.map_err(failed)?;
        let kept = kept.ok_or_else(|| unusable("datasource does not exist".to_owned()))?;
        let source = kept.source;
        let index = match (source.state, source.current_index.as_ref()) {
            (State::Available, _) if source.is_expired(now()) => None,
            (State::Available, index) => index,
            (state, _) => {
                return Err(unusable(format!(
                    "datasource {} is not in an available state, current state is {}.",
                    source.name,
                    state.name()
                )));
            }
        };
        let Some(index) = index else {
            return Ok(vec![Value::Bool(false); request.texts.len()]);
        };
        match sources.places(index, &request.texts).await {
            // The database was replaced just now, and the datasource names the new one.
            Err(gone) if gone.status == 404 && last.as_ref() != Some(index) => {
                last = Some(index.clone());
            }
            places => return places.map_err(failed),
        }
    }
}
