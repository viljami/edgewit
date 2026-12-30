//! What `Processors` and the digests of texts do, which scripts of ingest pipelines have (ADR 0487): the same as the processors
//! of those names.

use edgewit_painless::{
    classes::Done,
    fault::{Fault, null, thrown},
    value::{MapKind, Value, show},
};
use sha1::{Digest, Sha1};
use sha2::Sha256;

use super::json::value_of;
use crate::{
    error::{ErrorKind, IndexError},
    ingest::processor::{byte_size, read_json, url_decode},
    snapshot::blobs::hex,
};

/// What the method `name` gives for `of`.
pub(super) fn done(name: &str, of: &[Value]) -> Done {
    let [of] = of else {
        return Err(null());
    };
    if name == "json" {
        return match of {
            Value::Null => Ok(Value::Null),
            of => read_json(&show(of))
                .map(|json| value_of(&json, MapKind::Linked))
                .map_err(fault),
        };
    }
    let Value::Text(text) = of else {
        return Err(missing(name));
    };
    Ok(match name {
        "bytes" => Value::Long(byte_size(text).map_err(fault)?),
        "lowercase" => Value::text(text.to_lowercase()),
        "uppercase" => Value::text(text.to_uppercase()),
        "sha1" => Value::text(hex(&Sha1::digest(text.as_bytes()))),
        "sha256" => Value::text(hex(&Sha256::digest(text.as_bytes()))),
        _ => Value::text(url_decode(text).map_err(fault)?),
    })
}

/// What Java says of a method that is given nothing.
fn missing(name: &str) -> Fault {
    let why = match name {
        "bytes" => {
            "Cannot invoke \"org.opensearch.core.common.unit.ByteSizeValue.getBytes()\" because the return value of \"org.opensearch.core.common.unit.ByteSizeValue.parseBytesSizeValue(String, org.opensearch.core.common.unit.ByteSizeValue, String)\" is null"
        }
        "lowercase" => {
            "Cannot invoke \"String.toLowerCase(java.util.Locale)\" because \"value\" is null"
        }
        "uppercase" => {
            "Cannot invoke \"String.toUpperCase(java.util.Locale)\" because \"value\" is null"
        }
        _ => "Cannot invoke \"String.length()\" because \"s\" is null",
    };
    thrown("NullPointerException", why)
}

/// `error` as a script throws it.
pub(crate) fn fault(error: IndexError) -> Fault {
    let class = match error.kind {
        ErrorKind::ParseException => "ParseException",
        ErrorKind::IllegalStateException => "IllegalStateException",
        ErrorKind::UnsupportedOperationException => "UnsupportedOperationException",
        ErrorKind::NumberFormatException => "NumberFormatException",
        ErrorKind::IoException => "IOException",
        _ => "IllegalArgumentException",
    };
    thrown(class, error.reason)
}
