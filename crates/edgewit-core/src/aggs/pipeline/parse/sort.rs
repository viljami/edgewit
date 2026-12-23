//! The body of `bucket_sort`.
//! <https://docs.opensearch.org/3.10/aggregations/pipeline/bucket-sort/>

use super::{Body, Common, Json, Kind, Pipeline, invalid, unknown};
use crate::{error::IndexError, json_tree::Field};

pub(super) fn bucket_sort(body: &Body<'_>) -> Result<Pipeline, IndexError> {
    let mut common = Common::default();
    let mut descending = Vec::new();
    let (mut from, mut size) = (0, None);
    for field in body.fields {
        let whole = |least: i64, kind: &str| {
            let read = match &field.value.kind {
                Json::Number(number) => number.as_i64(),
                Json::String(text) => text.trim().parse().ok(),
                _ => None,
            };
            let read = read.ok_or_else(|| invalid(body.kind, field))?;
            if read < least {
                let name = &field.name;
                return Err(refused(
                    field,
                    format!("[{name}] must be a {kind} integer: [{read}]"),
                ));
            }
            Ok(usize::try_from(read).unwrap_or(usize::MAX))
        };
        match field.name.as_str() {
            "sort" => {
                for (path, is_descending) in sorts(field)? {
                    common.paths.push((String::new(), path));
                    descending.push(is_descending);
                }
            }
            "from" => from = whole(0, "non-negative")?,
            "size" => size = Some(whole(1, "positive")?),
            "gap_policy" => body.wrapped(&mut common, field)?,
            _ => return Err(unknown(body.kind, field)),
        }
    }
    Ok(common.pipeline(Kind::BucketSort {
        descending,
        from,
        size,
    }))
}

/// The error of a `bucket_sort` field that parses but may not be.
fn refused(field: &Field, reason: String) -> IndexError {
    let what = format!("failed to parse field [{}]", field.name);
    let cause = IndexError::illegal_argument(reason);
    IndexError::x_content(field.value.pos, "bucket_sort", &what, Some(cause))
}

/// The `sort` of a `bucket_sort`: paths, or objects from a path to its order; each path with whether it is descending.
fn sorts(field: &Field) -> Result<Vec<(String, bool)>, IndexError> {
    let items = match &field.value.kind {
        Json::Array(items) => items.as_slice(),
        Json::Object(_) => std::slice::from_ref(&field.value),
        _ => {
            let what = format!(
                "sort doesn't support values of type: {}",
                field.value.token()
            );
            return Err(IndexError::x_content(
                field.value.pos,
                "bucket_sort",
                &what,
                None,
            ));
        }
    };
    let mut sorts = Vec::new();
    for item in items {
        match &item.kind {
            Json::String(path) => sorts.push((path.clone(), false)),
            Json::Object(entries) => {
                for entry in entries {
                    sorts.push((entry.name.clone(), is_descending(field, entry)?));
                }
            }
            _ => return Err(invalid("bucket_sort", field)),
        }
    }
    if sorts.iter().any(|(path, _)| path == "_score") {
        return Err(refused(
            field,
            "[bucket_sort] only supports field based sorting; incompatible sort: [_score]"
                .to_owned(),
        ));
    }
    Ok(sorts)
}

/// The direction of a sort: `"desc"`, or an object with it as `order`, whose other options change nothing for buckets.
fn is_descending(sort: &Field, entry: &Field) -> Result<bool, IndexError> {
    let order = match &entry.value.kind {
        Json::Object(options) => match options.iter().find(|option| option.name == "order") {
            Some(order) => &order.value,
            None => return Ok(false),
        },
        _ => &entry.value,
    };
    match order.as_str().map(str::to_ascii_lowercase).as_deref() {
        Some("asc") => Ok(false),
        Some("desc") => Ok(true),
        _ => Err(invalid("bucket_sort", sort)),
    }
}
