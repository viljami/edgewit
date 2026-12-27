//! Objects of documents that a search shows without their `_id`.

use serde_json::Value;

/// Takes the `_id` from the objects among the inner hits of `shown`, as the search with `stored_fields: _none_` that
/// found them does with its own hits.
pub fn hide_ids(shown: &mut [Value]) {
    for hit in shown {
        let Some(groups) = hit.get_mut("inner_hits").and_then(Value::as_object_mut) else {
            continue;
        };
        for group in groups.values_mut() {
            let Some(hits) = group["hits"]["hits"].as_array_mut() else {
                continue;
            };
            for hit in hits.iter_mut().filter_map(Value::as_object_mut) {
                if hit.contains_key("_nested") {
                    hit.remove("_id");
                }
            }
            hide_ids(hits);
        }
    }
}

#[cfg(test)]
mod tests;
