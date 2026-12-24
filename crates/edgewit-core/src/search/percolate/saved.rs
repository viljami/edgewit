//! The saved query of a document.

use tantivy::{DocAddress, TantivyDocument, schema::Value as _};

use crate::{
    error::IndexError,
    json_tree::{self, Kind, Node},
    search::{
        compile::Context,
        query::{self, Query},
    },
};

/// The query that the document at `address`, or the object with that place, has in `field`, if any.
///
/// # Errors
///
/// Any failure to read the document or the query.
pub fn at(
    ctx: &Context<'_>,
    address: DocAddress,
    field: &str,
) -> Result<Option<Query>, IndexError> {
    if let Some(objects) = ctx.nesting.scope() {
        let object = json_tree::parse(&objects.value(address.doc_id).to_string()).ok();
        let field = field.strip_prefix(objects.path()).unwrap_or(field);
        let query = object
            .as_ref()
            .and_then(|object| find(object, field.trim_start_matches('.')));
        return query.map(query::parse).transpose();
    }
    let doc: TantivyDocument = ctx
        .searcher
        .doc(address)
        .map_err(|err| IndexError::from(std::io::Error::other(err)))?;
    let source = doc.get_first(ctx.schema.source);
    let source = source
        .and_then(|source| source.as_bytes())
        .and_then(|source| std::str::from_utf8(source).ok());
    let Some(source) = source.and_then(|source| json_tree::parse(source).ok()) else {
        return Ok(None);
    };
    find(&source, field).map(query::parse).transpose()
}

/// What `node` has at the dotted `path`, a name with dots read as a path: the first value of a list.
fn find<'n>(node: &'n Node, path: &str) -> Option<&'n Node> {
    match &node.kind {
        Kind::Array(items) => items.iter().find_map(|item| find(item, path)),
        Kind::Object(_) if path.is_empty() => Some(node),
        Kind::Object(fields) => fields.iter().find_map(|field| {
            let rest = path.strip_prefix(field.name.as_str())?;
            if rest.is_empty() {
                find(&field.value, "")
            } else {
                find(&field.value, rest.strip_prefix('.')?)
            }
        }),
        _ => None,
    }
}
