//! Snapshot redaction shared by the e2e test binaries.
//!
//! It lives under `tests/`, not in `src/`: `insta` is a dev-dependency, which the library target cannot use.

use insta::{
    Settings,
    internals::{Content, ContentPath},
};

/// Settings that replace the value at each of `selectors` with its JSON type, like `"[string]"`.
///
/// A volatile value (a node name, a UUID, build metadata, a cluster-state counter) then drops out of the
/// snapshot, while the field's presence and type stay pinned.
pub fn redacting(selectors: &[&str]) -> Settings {
    let mut settings = Settings::clone_current();
    for selector in selectors {
        settings.add_dynamic_redaction(selector, |value, path| json_type(&value, &path));
    }
    settings
}

fn json_type(value: &Content, path: &ContentPath<'_>) -> String {
    let name = match value.resolve_inner() {
        Content::Bool(_) => "bool",
        Content::String(_) => "string",
        Content::U64(_) | Content::I64(_) => "integer",
        Content::F64(_) => "float",
        other => panic!("{path} is not a JSON scalar: {other:?}"),
    };
    format!("[{name}]")
}
