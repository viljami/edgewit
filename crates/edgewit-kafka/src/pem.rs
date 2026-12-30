//! Certificates and keys as PEM. Settings often have them on one line, which other readers refuse and Kafka's takes.

use base64::{Engine, engine::general_purpose::STANDARD};

const BEGIN: &str = "-----BEGIN ";
const DASHES: &str = "-----";

/// The contents of the blocks of `text` whose label ends with `label`. `None` when a block is damaged.
pub fn blocks(text: &str, label: &str) -> Option<Vec<Vec<u8>>> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some((_, begun)) = rest.split_once(BEGIN) {
        let (name, begun) = begun.split_once(DASHES)?;
        let (body, after) = begun.split_once(&format!("-----END {name}-----"))?;
        rest = after;
        if name.ends_with(label) {
            let body: String = body.split_whitespace().collect();
            found.push(STANDARD.decode(body).ok()?);
        }
    }
    Some(found)
}

#[cfg(test)]
mod tests;
