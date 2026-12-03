use axum::http::StatusCode;
use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use serde_json::json;
use std::env;

use crate::api::AppState;
use crate::registry::RegistryError;
use crate::schema::definition::IndexDefinition;

fn is_management_enabled() -> bool {
    env::var("EDGEWIT_API_INDEX_MANAGEMENT_ENABLED")
        .unwrap_or_else(|_| "true".to_string())
        .to_lowercase()
        == "true"
}

#[utoipa::path(
    put,
    path = "/indexes/{index}",
    request_body = IndexDefinition,
    responses(
        (status = 200, description = "Index created/updated successfully"),
        (status = 400, description = "Invalid schema"),
        (status = 403, description = "API management disabled")
    )
)]
pub async fn create_index_handler(
    State(state): State<AppState>,
    Path(index): Path<String>,
    Json(payload): Json<IndexDefinition>,
) -> impl IntoResponse {
    create_index_handler_with_management(state, index, payload, is_management_enabled()).await
}

async fn create_index_handler_with_management(
    state: AppState,
    index: String,
    mut payload: IndexDefinition,
    management_enabled: bool,
) -> impl IntoResponse {
    if !management_enabled {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error": "Index management via API is disabled"})),
        );
    }

    // Ensure the payload name matches the URL path
    if payload.name != index {
        payload.name.clone_from(&index);
    }

    // Validate and register/upsert in memory
    match state.registry.upsert(payload.clone()) {
        Ok(()) => {
            // Persist to disk
            let indexes_dir = state.data_dir.join("indexes");
            if let Err(e) = std::fs::create_dir_all(&indexes_dir) {
                tracing::error!("Failed to create indexes directory: {}", e);
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({"error": "Failed to create directory on disk"})),
                );
            }

            let file_path = indexes_dir.join(format!("{index}.index.yaml"));
            match serde_yaml::to_string(&payload) {
                Ok(yaml_str) => {
                    if let Err(e) = std::fs::write(&file_path, yaml_str) {
                        tracing::error!("Failed to write index definition to disk: {}", e);
                        return (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Json(json!({"error": "Failed to persist index definition"})),
                        );
                    }
                }
                Err(e) => {
                    tracing::error!("Failed to serialize index definition: {}", e);
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({"error": "Failed to serialize definition"})),
                    );
                }
            }

            (
                StatusCode::OK,
                Json(json!({"message": "Index updated successfully"})),
            )
        }
        Err(RegistryError::ValidationError(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": format!("Validation failed: {}", e)})),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": format!("Internal error: {}", e)})),
        ),
    }
}

#[utoipa::path(
    get,
    path = "/indexes/{index}",
    responses(
        (status = 200, description = "Index definition returned", body = IndexDefinition),
        (status = 404, description = "Index not found")
    )
)]
pub async fn get_index_handler(
    State(state): State<AppState>,
    Path(index): Path<String>,
) -> impl IntoResponse {
    match state.registry.get(&index) {
        Some(def) => (StatusCode::OK, Json(json!(def))),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "Index not found"})),
        ),
    }
}

#[utoipa::path(
    get,
    path = "/indexes",
    responses(
        (status = 200, description = "List of all index definitions", body = Vec<IndexDefinition>)
    )
)]
pub async fn list_indexes_handler(State(state): State<AppState>) -> impl IntoResponse {
    let indexes = state.registry.list();
    (StatusCode::OK, Json(json!(indexes)))
}

#[utoipa::path(
    delete,
    path = "/indexes/{index}",
    responses(
        (status = 200, description = "Index deleted successfully"),
        (status = 403, description = "API management disabled"),
        (status = 404, description = "Index not found")
    )
)]
pub async fn delete_index_handler(
    State(state): State<AppState>,
    Path(index): Path<String>,
) -> impl IntoResponse {
    delete_index_handler_with_management(state, index, is_management_enabled()).await
}

async fn delete_index_handler_with_management(
    state: AppState,
    index: String,
    management_enabled: bool,
) -> impl IntoResponse {
    if !management_enabled {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error": "Index management via API is disabled"})),
        );
    }

    match state.registry.remove(&index) {
        Ok(_) => {
            let indexes_dir = state.data_dir.join("indexes");
            let file_path = indexes_dir.join(format!("{index}.index.yaml"));

            // Try to delete the yaml file
            if file_path.exists()
                && let Err(e) = std::fs::remove_file(&file_path)
            {
                tracing::error!("Failed to delete index definition file: {}", e);
            }

            // Wipe data
            let index_data_dir = indexes_dir.join(&index);
            if index_data_dir.exists()
                && let Err(e) = std::fs::remove_dir_all(&index_data_dir)
            {
                tracing::error!("Failed to delete index data directory: {}", e);
            }

            (
                StatusCode::OK,
                Json(json!({"message": "Index deleted successfully"})),
            )
        }
        Err(RegistryError::NotFound(_)) => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "Index not found"})),
        ),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": format!("Internal error: {}", e)})),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index_manager::IndexManager;
    use crate::registry::IndexRegistry;
    use crate::schema::definition::{
        CompressionOption, FieldDefinition, FieldType, PartitionStrategy, SchemaMode,
    };
    use axum::{body::to_bytes, response::IntoResponse};
    use metrics_exporter_prometheus::PrometheusBuilder;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use tempfile::TempDir;
    use tokio::sync::mpsc;

    fn test_definition(name: &str) -> IndexDefinition {
        let mut fields = HashMap::new();
        fields.insert(
            "timestamp".to_string(),
            FieldDefinition {
                field_type: FieldType::Datetime,
                indexed: true,
                stored: false,
                fast: true,
                optional: false,
                default: None,
            },
        );
        IndexDefinition {
            name: name.to_string(),
            description: None,
            timestamp_field: "timestamp".to_string(),
            mode: SchemaMode::Dynamic,
            partition: PartitionStrategy::None,
            retention: None,
            compression: CompressionOption::Zstd,
            fields,
            settings: HashMap::new(),
        }
    }

    fn test_state(data_dir: PathBuf, registry: IndexRegistry) -> AppState {
        let (wal_sender, _wal_receiver) = mpsc::channel(1);
        AppState {
            wal_sender,
            index_manager: IndexManager::new(data_dir.clone(), registry.clone(), 1),
            prometheus_handle: PrometheusBuilder::new().build_recorder().handle(),
            registry,
            data_dir,
        }
    }

    #[tokio::test]
    async fn test_get_and_list_index_definitions() {
        let temp_dir = TempDir::new().unwrap();
        let registry = IndexRegistry::new();
        registry.register(test_definition("logs")).unwrap();
        let state = test_state(temp_dir.path().to_path_buf(), registry);

        let response = get_index_handler(State(state.clone()), Path("logs".to_string()))
            .await
            .into_response();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let definition: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(definition["name"], "logs");
        assert_eq!(definition["timestamp_field"], "timestamp");

        let response = get_index_handler(State(state.clone()), Path("missing".to_string()))
            .await
            .into_response();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        let response = list_indexes_handler(State(state)).await.into_response();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let definitions: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
        assert_eq!(definitions.len(), 1);
        assert_eq!(definitions[0]["name"], "logs");
    }

    #[tokio::test]
    async fn test_create_and_delete_index_definition() {
        let temp_dir = TempDir::new().unwrap();
        let registry = IndexRegistry::new();
        let state = test_state(temp_dir.path().to_path_buf(), registry.clone());

        let response = create_index_handler_with_management(
            state.clone(),
            "logs".to_string(),
            test_definition("payload-name"),
            true,
        )
        .await
        .into_response();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(registry.get("logs").is_some());
        assert!(registry.get("payload-name").is_none());
        let definition_path = temp_dir.path().join("indexes/logs.index.yaml");
        assert!(definition_path.exists());
        assert_eq!(
            IndexDefinition::from_file(&definition_path).unwrap().name,
            "logs"
        );

        let mut invalid_definition = test_definition("invalid");
        invalid_definition.fields.clear();
        invalid_definition.partition = PartitionStrategy::Daily;
        let response = create_index_handler_with_management(
            state.clone(),
            "invalid".to_string(),
            invalid_definition,
            true,
        )
        .await
        .into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert!(registry.get("invalid").is_none());

        let index_data_path = temp_dir.path().join("indexes/logs");
        std::fs::create_dir_all(&index_data_path).unwrap();
        std::fs::write(index_data_path.join("marker"), "index data").unwrap();

        let response =
            delete_index_handler_with_management(state.clone(), "logs".to_string(), true)
                .await
                .into_response();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(registry.get("logs").is_none());
        assert!(!definition_path.exists());
        assert!(!index_data_path.exists());

        let response =
            delete_index_handler_with_management(state.clone(), "missing".to_string(), true)
                .await
                .into_response();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        let response = create_index_handler_with_management(
            state.clone(),
            "blocked".to_string(),
            test_definition("blocked"),
            false,
        )
        .await
        .into_response();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(registry.get("blocked").is_none());

        let response = delete_index_handler_with_management(state, "missing".to_string(), false)
            .await
            .into_response();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
}
