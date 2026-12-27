//! The indices of a container and the pipeline that finds out what its facts mean.

use edgewit_ml::Refusal;
use serde_json::{Value, json};

use crate::{
    CONTAINER, CREATED, EMBEDDING, MEMORY, NAMESPACE, OWNER, SESSION, TAGS, UPDATED,
    config::{Config, Embedding},
    expiry::{BASELINE, PINNED},
    kind::Kind,
    retention::{COUNT, DAYS, POLICY},
};

/// The index with the containers.
pub const CONTAINERS: &str = ".plugins-ml-am-memory-container";

const TIME: &str = "strict_date_time||epoch_millis";

fn word() -> Value {
    json!({"type": "keyword"})
}

fn text() -> Value {
    json!({"type": "text"})
}

fn map() -> Value {
    json!({"type": "flat_object"})
}

fn time() -> Value {
    json!({"type": "date", "format": TIME})
}

/// How a document has its owner.
fn owner() -> Value {
    let words = json!({"type": "text", "fields": {"keyword": word()}});
    let mut name = words.clone();
    name["fields"]["keyword"]["ignore_above"] = json!(256);
    json!({"type": "nested", "properties": {
        "name": name, "backend_roles": words, "roles": words, "custom_attribute_names": words,
    }})
}

/// The mapping of the index with the containers.
#[must_use]
pub fn containers() -> Value {
    let (number, flag) = (json!({"type": "integer"}), json!({"type": "boolean"}));
    let limits = json!({"properties": {DAYS: number, COUNT: number}});
    let configuration = json!({
        POLICY: {"properties": {
            "sessions": limits, "long-term": limits, "history": {"properties": {COUNT: number}},
        }},
        "index_prefix": word(), "llm_id": word(), "embedding_model_type": word(),
        "embedding_model_id": word(), "embedding_dimension": number, "max_infer_size": number,
        "disable_history": flag, "disable_session": flag, "use_system_index": flag,
        "index_settings": map(), "parameters": map(),
        "strategies": {"type": "nested", "properties": {
            "id": word(), "enabled": flag, "type": word(), NAMESPACE: word(), "configuration": map(),
        }},
    });
    json!({"_meta": {"schema_version": 3}, "properties": {
        "name": text(), "description": text(), "owner": owner(),
        "backend_roles": {"type": "text", "fields": {"keyword": word()}},
        CREATED: time(), UPDATED: time(), "tenant_id": word(),
        "configuration": {"properties": configuration}, BASELINE: time(),
    }})
}

/// The settings and the mapping of the index with the memories of `kind`, with as many `replicas` unless the container
/// says how it wants its index.
#[must_use]
pub fn body(config: &Config, kind: Kind, replicas: u64) -> Value {
    let name = match kind {
        Kind::Sessions => "session_index",
        Kind::Working => "working_memory_index",
        Kind::LongTerm => "long_term_memory_index",
        Kind::History => "long_term_memory_history_index",
    };
    let own = config.settings.get(name).filter(|own| own.is_object());
    let mut settings = own
        .cloned()
        .unwrap_or_else(|| json!({"number_of_shards": 1, "number_of_replicas": replicas}));
    if config.system {
        settings["index.hidden"] = json!(true);
    }
    let mut fields = json!({
        OWNER: word(), CONTAINER: word(), NAMESPACE: map(), "namespace_size": {"type": "integer"},
        CREATED: time(),
    });
    if kind != Kind::LongTerm {
        fields["tenant_id"] = word();
    }
    if kind != Kind::Working {
        fields[PINNED] = json!({"type": "boolean"});
    }
    let (version, own) = match kind {
        Kind::Sessions => (
            2,
            json!({
                "owner": owner(), "summary": text(), "metadata": map(), "agents": map(),
                "additional_info": map(), UPDATED: time(),
            }),
        ),
        Kind::Working => (
            3,
            json!({
                "owner": owner(), "payload_type": word(), SESSION: word(),
                "messages": {"type": "nested", "properties": {"role": word(), "content": map()}},
                "message_id": {"type": "integer"}, "binary_data": {"type": "binary"},
                "structured_data": map(), "structured_data_blob": {"type": "object", "enabled": false},
                "infer": {"type": "boolean"}, "metadata": map(), TAGS: map(), "parameters": map(),
                "checkpoint_id": word(), UPDATED: time(),
            }),
        ),
        Kind::LongTerm => {
            if let Some((_, Embedding::Dense(_))) = config.embedding {
                settings["index.knn"] = json!(true);
            }
            if let Some(index) = config.index(kind) {
                settings["index.default_pipeline"] = pipeline_name(&index).into();
            }
            let embedding = config.embedding.as_ref().map(|(_, embedding)| *embedding);
            (
                2,
                json!({
                    MEMORY: text(), "strategy_id": word(), "strategy_type": word(), TAGS: map(),
                    UPDATED: time(), EMBEDDING: embedding.map(field),
                }),
            )
        }
        Kind::History => (
            2,
            json!({
                "memory_id": word(), "action": word(), "before": map(), "after": map(), TAGS: map(),
                "error": text(),
            }),
        ),
    };
    if let (Some(fields), Value::Object(own)) = (fields.as_object_mut(), own) {
        fields.extend(own);
    }
    json!({
        "settings": settings,
        "mappings": {"_meta": {"schema_version": version}, "properties": fields},
    })
}

fn field(embedding: Embedding) -> Value {
    match embedding {
        Embedding::Dense(dimension) => json!({
            "type": "knn_vector", "dimension": dimension,
            "method": {
                "name": "hnsw", "engine": "lucene", "space_type": "cosinesimil",
                "parameters": {"ef_construction": 100, "m": 16},
            },
        }),
        Embedding::Sparse => json!({"type": "rank_features"}),
    }
}

/// The pipeline of the index with facts, called `index`.
#[must_use]
pub fn pipeline_name(index: &str) -> String {
    format!("{index}-embedding")
}

/// What it does; `None` without a model that finds memories.
#[must_use]
pub fn pipeline(config: &Config) -> Option<Value> {
    let (model, embedding) = config.embedding.as_ref()?;
    let processor = match embedding {
        Embedding::Dense(_) => "text_embedding",
        Embedding::Sparse => "sparse_encoding",
    };
    Some(json!({
        "description": "Agentic Memory Text embedding pipeline",
        "processors": [{processor: {"model_id": model, "field_map": {MEMORY: EMBEDDING}}}],
    }))
}

/// Checks that the facts of a container can go to an index that is there already, with the `fields` of its mapping and the
/// `pipeline` before it.
///
/// # Errors
///
/// It is for another model, or for something else.
pub fn check_shared(
    config: &Config,
    index: &str,
    fields: &Value,
    pipeline: Option<&Value>,
) -> Result<(), Refusal> {
    let refused = |what: &str| {
        Err(Refusal::bad(format!(
            "Cannot create memory container: {what}. Please use a different index_prefix to create your memory container."
        )))
    };
    let field = &fields[EMBEDDING];
    let there = match field["type"].as_str() {
        Some("knn_vector") => Embedding::Dense(field["dimension"].as_i64().unwrap_or_default()),
        Some("rank_features") => Embedding::Sparse,
        _ => {
            return refused(&format!(
                "Index '{index}' already exists but the mapping is malformed or missing embedding configuration. This index may have been created by another process or is corrupted"
            ));
        }
    };
    let name = pipeline_name(index);
    let Some(pipeline) = pipeline else {
        return refused(&format!(
            "Index '{index}' exists but the required ingest pipeline '{name}' is missing. This indicates an incomplete or corrupted setup"
        ));
    };
    let processors = pipeline["processors"].as_array().into_iter().flatten();
    let model = processors
        .flat_map(|processor| ["text_embedding", "sparse_encoding"].map(|name| &processor[name]))
        .find_map(|options| options["model_id"].as_str());
    let Some(model) = model else {
        return refused(&format!(
            "Ingest pipeline '{name}' exists but is not configured correctly (missing model_id in processor). This indicates a malformed pipeline configuration"
        ));
    };
    let Some((asked, embedding)) = &config.embedding else {
        return Ok(());
    };
    compare(&config.prefix, (model, there), (asked, *embedding))
}

fn compare(
    prefix: &str,
    there: (&str, Embedding),
    asked: (&str, Embedding),
) -> Result<(), Refusal> {
    let line = |what: &str, there: &str, asked: &str| {
        format!("  • {what}: existing={there}, requested={asked}\n")
    };
    let mut other = String::new();
    if there.0 != asked.0 {
        let (there, asked) = (format!("'{}'", there.0), format!("'{}'", asked.0));
        other.push_str(&line("embedding_model_id", &there, &asked));
    }
    if there.1.name() != asked.1.name() {
        let (there, asked) = (format!("'{}'", there.1), format!("'{}'", asked.1));
        other.push_str(&line("embedding_model_type", &there, &asked));
    }
    let size = |embedding| match embedding {
        Embedding::Dense(dimension) => format!("{dimension}"),
        Embedding::Sparse => "null".to_owned(),
    };
    if matches!(asked.1, Embedding::Dense(_)) && size(there.1) != size(asked.1) {
        other.push_str(&line("dimension", &size(there.1), &size(asked.1)));
    }
    if other.is_empty() {
        return Ok(());
    }
    let (model, embedding) = there;
    let dimension = match embedding {
        Embedding::Dense(dimension) => format!("\n  dimension: {dimension}"),
        Embedding::Sparse => String::new(),
    };
    Err(Refusal::bad(format!(
        "Cannot create memory container: Embedding configuration conflicts with existing shared index.\n\nIndex prefix '{prefix}' is already in use with different settings:\n{other}\nThis shared index was configured with:\n  embedding_model_id: \"{model}\"\n  embedding_model_type: \"{embedding}\"{dimension}\n\nTo resolve this issue, you can either:\n1. Use a different index_prefix for this container\n2. Match the existing configuration in your request"
    )))
}

#[cfg(test)]
mod tests;
