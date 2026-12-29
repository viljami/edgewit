//! JSON Patch (RFC 6902) as the security REST API takes it: only `add`, `replace` and `remove`, with JSON Pointer
//! paths (RFC 6901).

use serde_json::Value;

/// One operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    pub op: Op,
    /// The pointer, split into unescaped tokens.
    pub path: Vec<String>,
    pub value: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Add,
    Replace,
    Remove,
}

/// The operations of a PATCH body.
///
/// # Errors
///
/// OpenSearch's messages: `Wrong request body` for a body that is not an array of objects, `Unsupported patch
/// operation: <op>. Supported are: add,replace,remove`, or `Error in JSON patch: <why>`.
pub fn parse(body: &Value) -> Result<Vec<Operation>, String> {
    let Value::Array(items) = body else {
        return Err("Wrong request body".to_owned());
    };
    if items.is_empty() {
        return Err("Wrong request body".to_owned());
    }
    items
        .iter()
        .map(|item| {
            let Value::Object(item) = item else {
                return Err("Wrong request body".to_owned());
            };
            let op = match item.get("op").and_then(Value::as_str) {
                Some("add") => Op::Add,
                Some("replace") => Op::Replace,
                Some("remove") => Op::Remove,
                Some(other) => {
                    return Err(format!(
                        "Unsupported patch operation: {other}. Supported are: add,replace,remove"
                    ));
                }
                None => return Err("Error in JSON patch: missing field \"op\"".to_owned()),
            };
            let path = item
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| "Error in JSON patch: missing field \"path\"".to_owned())?;
            let value = item.get("value").cloned();
            if op != Op::Remove && value.is_none() {
                return Err("Error in JSON patch: missing field \"value\"".to_owned());
            }
            Ok(Operation {
                op,
                path: pointer(path)?,
                value,
            })
        })
        .collect()
}

/// The tokens of a JSON Pointer: `""` is the whole document, `/a~1b/c` is `["a/b", "c"]`.
fn pointer(path: &str) -> Result<Vec<String>, String> {
    if path.is_empty() {
        return Ok(Vec::new());
    }
    let Some(rest) = path.strip_prefix('/') else {
        return Err(format!(
            "Error in JSON patch: invalid path [{path}]: a JSON Pointer starts with '/'"
        ));
    };
    Ok(rest
        .split('/')
        .map(|token| token.replace("~1", "/").replace("~0", "~"))
        .collect())
}

/// Applies `operations` to `document` in order. On error the document may be partly changed; callers patch a copy.
///
/// # Errors
///
/// A path that does not exist (for `replace`, or the parent of any), or an array index out of range.
pub fn apply(document: &mut Value, operations: &[Operation]) -> Result<(), String> {
    for operation in operations {
        apply_one(document, operation)
            .map_err(|why| format!("Error in JSON patch: {why} [/{}]", operation.path.join("/")))?;
    }
    Ok(())
}

fn apply_one(document: &mut Value, operation: &Operation) -> Result<(), String> {
    let Some((last, parents)) = operation.path.split_last() else {
        return match (operation.op, &operation.value) {
            (Op::Remove, _) => Err("cannot remove the whole document".to_owned()),
            (_, Some(value)) => {
                *document = value.clone();
                Ok(())
            }
            (_, None) => Err("missing value".to_owned()),
        };
    };
    let mut parent = &mut *document;
    for token in parents {
        parent = child(parent, token).ok_or("no such path")?;
    }
    let value = operation.value.clone();
    match parent {
        Value::Object(map) => match operation.op {
            Op::Add => {
                map.insert(last.clone(), value.unwrap_or(Value::Null));
            }
            Op::Replace => {
                let slot = map.get_mut(last).ok_or("no such path")?;
                *slot = value.unwrap_or(Value::Null);
            }
            Op::Remove => {
                // As in OpenSearch, what is not there counts as removed.
                map.remove(last);
            }
        },
        Value::Array(items) => {
            let at = if operation.op == Op::Add && last == "-" {
                items.len()
            } else {
                last.parse::<usize>().map_err(|_| "not an array index")?
            };
            let limit = if operation.op == Op::Add {
                items.len()
            } else {
                items.len().saturating_sub(1)
            };
            if at > limit || (operation.op != Op::Add && items.is_empty()) {
                return Err("array index out of range".to_owned());
            }
            match operation.op {
                Op::Add => items.insert(at, value.unwrap_or(Value::Null)),
                Op::Replace => items[at] = value.unwrap_or(Value::Null),
                Op::Remove => {
                    items.remove(at);
                }
            }
        }
        _ => return Err("no such path".to_owned()),
    }
    Ok(())
}

fn child<'a>(value: &'a mut Value, token: &str) -> Option<&'a mut Value> {
    match value {
        Value::Object(map) => map.get_mut(token),
        Value::Array(items) => items.get_mut(token.parse::<usize>().ok()?),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
