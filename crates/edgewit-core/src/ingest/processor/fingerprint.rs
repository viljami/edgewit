//! `fingerprint`: a hash of the names and values of some fields (`fields`), or of every field but some
//! (`exclude_fields`), written to `target_field` as `<method>:<base64>`, as OpenSearch 2.16 and later compute it.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/fingerprint/>

use std::fmt::Write as _;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use md5::Md5;
use serde_json::Value;
use sha1::{Digest, Sha1};
use sha2::Sha256;
use sha3::Sha3_256;

use super::{Env, Flow, Step};
use crate::{
    error::IndexError,
    ingest::{config::Config, document::Document, java},
};

const METHODS: [&str; 4] = [
    "MD5@2.16.0",
    "SHA-1@2.16.0",
    "SHA-256@2.16.0",
    "SHA3-256@2.16.0",
];

/// Fields a fingerprint never takes: the document's metadata.
const METADATA: [&str; 7] = [
    "_index",
    "_id",
    "_routing",
    "_version",
    "_version_type",
    "_if_seq_no",
    "_if_primary_term",
];

#[derive(Debug)]
struct Fingerprint {
    fields: Vec<String>,
    exclude: Vec<String>,
    method: &'static str,
    target: String,
    ignore_missing: bool,
}

/// Parses `fingerprint`: `fields`, `exclude_fields`, `hash_method`, `target_field`, `ignore_missing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for both `fields` and `exclude_fields`, empty field names, or an unknown method.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let fields = config.opt_list("fields")?.unwrap_or_default();
    let exclude = config.opt_list("exclude_fields")?.unwrap_or_default();
    for (name, list) in [("fields", &fields), ("exclude_fields", &exclude)] {
        if list.iter().any(String::is_empty) {
            return Err(config.error(
                Some(name),
                format!("[{name}] field name cannot be null nor empty"),
            ));
        }
    }
    if !fields.is_empty() && !exclude.is_empty() {
        return Err(config.error(
            Some("fields"),
            "[fields] either fields or exclude_fields can be set",
        ));
    }
    let method = config
        .opt_string("hash_method")?
        .unwrap_or_else(|| METHODS[1].to_owned());
    let Some(method) = METHODS.into_iter().find(|known| *known == method) else {
        return Err(config.error(
            Some("hash_method"),
            "[hash_method] hash method must be MD5@2.16.0, SHA-1@2.16.0, SHA-256@2.16.0 or SHA3-256@2.16.0",
        ));
    };
    Ok(Box::new(Fingerprint {
        fields,
        exclude,
        method,
        target: config
            .opt_string("target_field")?
            .unwrap_or_else(|| "fingerprint".to_owned()),
        ignore_missing: config.boolean("ignore_missing", false)?,
    }))
}

/// `value`'s leaves under `name`, with their dotted names, sorted.
fn flatten(name: &str, value: &Value, out: &mut Vec<(String, String)>) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                flatten(&format!("{name}.{key}"), inner, out);
            }
        }
        other => out.push((name.to_owned(), java::to_string(other))),
    }
}

fn utf16_order(left: &str, right: &str) -> std::cmp::Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

impl Step for Fingerprint {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let mut names: Vec<String> = if self.fields.is_empty() {
            doc.ctx()
                .keys()
                .filter(|name| !self.exclude.contains(name))
                .cloned()
                .collect()
        } else {
            self.fields.clone()
        };
        names.retain(|name| !METADATA.contains(&name.as_str()));
        names.sort_by(|left, right| utf16_order(left, right));
        names.dedup();
        let mut text = String::new();
        for name in &names {
            if !doc.has(name) {
                if self.ignore_missing {
                    continue;
                }
                return Err(IndexError::illegal_argument(format!(
                    "field [{name}] doesn't exist"
                )));
            }
            let value = doc.get(name)?;
            let mut leaves = Vec::new();
            match value {
                Value::Object(map) => {
                    for (key, inner) in map {
                        flatten(&format!("{name}.{key}"), inner, &mut leaves);
                    }
                    leaves.sort_by(|(left, _), (right, _)| utf16_order(left, right));
                }
                other => leaves.push((name.clone(), java::to_string(other))),
            }
            for (key, leaf) in leaves {
                let _ = write!(text, "|{key}|{}:{leaf}", leaf.encode_utf16().count());
            }
        }
        if text.is_empty() {
            return Ok(Flow::Continue);
        }
        text.push('|');
        let digest = match self.method {
            "MD5@2.16.0" => Md5::digest(text.as_bytes()).to_vec(),
            "SHA-256@2.16.0" => Sha256::digest(text.as_bytes()).to_vec(),
            "SHA3-256@2.16.0" => Sha3_256::digest(text.as_bytes()).to_vec(),
            _ => Sha1::digest(text.as_bytes()).to_vec(),
        };
        let hash = format!("{}:{}", self.method, STANDARD.encode(digest));
        doc.set(&self.target, Value::String(hash))?;
        Ok(Flow::Continue)
    }
}

#[cfg(test)]
mod tests;
