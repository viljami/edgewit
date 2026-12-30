//! How the processors of a pipeline are read.

use std::sync::Arc;

use edgewit_neural_stats::usage;
use serde_json::{Map, Value};

use super::{
    Processor, Step, case, community, convert, csv, date, date_index, dissect, feature, fields,
    fingerprint, flow, foreach, geoip, grok, html, ip2geo, json, kv, list, ml_inference, routing,
    script::{self, Condition},
    set, sparse_encoding, split_document, text, text_chunking, text_embedding, user_agent,
};
use crate::{
    error::IndexError,
    ingest::{Stores, config::Config, document::Document, java, mustache::Template},
};

/// Parses a list of processors, `[{"<type>": {options}}, ...]`, from the option `name`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for anything that is not a list of processors.
pub fn parse_list(
    value: &Value,
    name: &str,
    stores: &Stores,
) -> Result<Vec<Processor>, IndexError> {
    let Value::Array(items) = value else {
        return Err(IndexError::parse(format!(
            "[{name}] property isn't a list, but of type [{}]",
            java::type_name(value)
        ))
        .with_metadata("property_name", name));
    };
    let mut processors = Vec::new();
    for item in items {
        let Value::Object(map) = item else {
            return Err(IndexError::parse(format!(
                "[{name}] property isn't a list of maps, but of type [{}]",
                java::type_name(item)
            ))
            .with_metadata("property_name", name));
        };
        for (kind, options) in map {
            processors.push(parse(kind, options, stores)?);
        }
    }
    Ok(processors)
}

/// Parses the processor `kind` with `options`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for an unknown type or wrong options, and a 400 for what Edgewit does not support.
pub fn parse(kind: &str, options: &Value, stores: &Stores) -> Result<Processor, IndexError> {
    let map: Map<String, Value> = match options {
        Value::Object(map) => map.clone(),
        Value::String(source) if kind == "script" => {
            Map::from_iter([("source".to_owned(), source.as_str().into())])
        }
        // `{"drop": null}` and the like have no options.
        Value::Null => Map::new(),
        other => {
            return Err(IndexError::parse(format!(
                "processor [{kind}] options isn't a map, but of type [{}]",
                java::type_name(other)
            ))
            .with_metadata("processor_type", kind));
        }
    };
    let usage = usage::ingest(kind, &map);
    let name = named(kind, &map);
    let tag = map.get("tag").and_then(Value::as_str).map(str::to_owned);
    let mut config = Config::new(kind, tag, map);
    let tag = config.opt_string("tag")?;
    let description = config.opt_string("description")?;
    let condition = config.take("if");
    let ignore_failure = config.boolean("ignore_failure", false)?;
    let on_failure = match config.take("on_failure") {
        None => Vec::new(),
        Some(value) => {
            let handlers = parse_list(&value, "on_failure", stores)?;
            if handlers.is_empty() {
                return Err(config.error(
                    Some("on_failure"),
                    "[on_failure] processors list cannot be empty",
                ));
            }
            handlers
        }
    };
    let step = step(&mut config, stores)?;
    let condition = condition.map(|given| Condition::read(&given, &config, stores));
    config.finish()?;
    Ok(Processor {
        kind: kind.to_owned(),
        name,
        counted: Arc::default(),
        tag,
        description,
        condition: condition.transpose()?,
        ignore_failure,
        on_failure,
        usage,
        step,
    })
}

/// What `_nodes/stats` calls the processor `kind` with `options`: its type, the pipeline that it runs and its tag.
fn named(kind: &str, options: &Map<String, Value>) -> String {
    let mut name = kind.to_owned();
    let mut add = |part: &str| {
        name.push(':');
        name.push_str(part);
    };
    if kind == "pipeline"
        && let Some(Ok(pipeline)) = options
            .get("name")
            .and_then(Value::as_str)
            .map(Template::parse)
    {
        add(&pipeline.render(&Document::new(Map::new(), &[], String::new())));
    }
    if let Some(tag) = options.get("tag").and_then(Value::as_str)
        && !tag.is_empty()
    {
        add(tag);
    }
    name
}

/// The step of the processor type `config.kind()`, from its own options.
fn step(config: &mut Config, stores: &Stores) -> Result<Box<dyn Step>, IndexError> {
    Ok(match config.kind() {
        "set" => set::set(config)?,
        "append" => set::append(config)?,
        "remove" => fields::remove(config)?,
        "remove_by_pattern" => fields::remove_by_pattern(config)?,
        "rename" => fields::rename(config)?,
        "copy" => fields::copy(config)?,
        "geojson-feature" => feature::feature(config)?,
        "dot_expander" => fields::dot_expander(config)?,
        "lowercase" | "uppercase" | "trim" | "urldecode" => case::parse(config)?,
        "convert" => convert::convert(config)?,
        "bytes" => convert::bytes(config)?,
        "split" => list::split(config)?,
        "split_to_fields" => list::split_to_fields(config)?,
        "join" => list::join(config)?,
        "sort" => list::sort(config)?,
        "gsub" => text::gsub(config)?,
        "json" => json::parse(config)?,
        "date" => date::parse(config)?,
        "drop" => flow::drop(config),
        "fail" => flow::fail(config)?,
        "pipeline" => flow::pipeline(config)?,
        "foreach" => foreach::parse(config, stores)?,
        "grok" => grok::parse(config)?,
        "dissect" => dissect::parse(config)?,
        "kv" => kv::parse(config)?,
        "csv" => csv::parse(config)?,
        "html_strip" => html::parse(config)?,
        "fingerprint" => fingerprint::parse(config)?,
        "community_id" => community::parse(config)?,
        "date_index_name" => date_index::parse(config)?,
        "user_agent" => user_agent::parse(config)?,
        "geoip" => geoip::parse(config, &stores.databases)?,
        "ip2geo" => ip2geo::parse(config)?,
        "hierarchical_routing" => routing::hierarchical(config)?,
        "acl_routing" => routing::acl(config)?,
        "temporal_routing" => routing::temporal(config)?,
        "split_document" => split_document::parse(config)?,
        "text_chunking" => text_chunking::parse(config)?,
        "sparse_encoding" => sparse_encoding::parse(config)?,
        "ml_inference" => ml_inference::parse(config)?,
        "text_embedding" => text_embedding::parse(config)?,
        "script" => script::parse(config, stores)?,
        kind if SUPPORTED_ELSEWHERE.contains(&kind) => {
            return Err(config.error(
                None,
                format!("the [{kind}] processor is not supported by Edgewit"),
            ));
        }
        kind => {
            return Err(config.error(None, format!("No processor type exists with name [{kind}]")));
        }
    })
}

/// Processor types OpenSearch 3.10 has that Edgewit does not run.
const SUPPORTED_ELSEWHERE: &[&str] = &["text_image_embedding"];
