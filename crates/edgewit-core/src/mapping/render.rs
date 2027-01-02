//! The fields of a mapping as `GET` shows them.

use serde_json::{Map, Value, json};

use super::{
    DEFAULT_DATE_FORMAT, FieldType, Options, Properties, binary, given as shared, hll, join, plane,
    semantic, shape,
};
use crate::{date_format::split_locale, fields::date_format};

/// `properties` as `GET` shows them, each field with its parameters from `options`; `prefix` is their parent's path
/// and a dot, or empty at the root.
pub(super) fn render_properties(properties: &Properties, prefix: &str, options: &Options) -> Value {
    let fields: Map<String, Value> = properties
        .iter()
        .filter(|(name, field)| {
            !field.is_hidden() && !join::is_parent(options, &format!("{prefix}{name}"))
        })
        .map(|(name, field)| {
            let path = format!("{prefix}{name}");
            let given = options.get(&path);
            let mut shown = match field.main() {
                FieldType::Object(inner) if inner.is_empty() => json!({ "type": "object" }),
                FieldType::Object(inner) => {
                    json!({ "properties": render_properties(inner, &format!("{path}."), options) })
                }
                date @ (FieldType::Date(_) | FieldType::DateNanos(_) | FieldType::Range(_)) => {
                    match split_locale(date_format(date)).1 {
                        DEFAULT_DATE_FORMAT => json!({ "type": field.name() }),
                        format => json!({ "type": field.name(), "format": format }),
                    }
                }
                FieldType::Text(text) => text.render(&|fields: &Properties| {
                    render_properties(fields, &format!("{path}."), options)
                }),
                FieldType::ScaledFloat(factor) => {
                    json!({ "type": field.name(), "scaling_factor": factor.get() })
                }
                FieldType::Alias(target) => json!({ "type": field.name(), "path": target }),
                FieldType::Completion(field) => field.render(),
                FieldType::GeoShape(field) => field.render(shape::SHAPE),
                FieldType::XyShape(field) => field.render(plane::SHAPE),
                FieldType::Knn(field) => field.render(),
                FieldType::Hll(precision) => hll::render(*precision),
                leaf => json!({ "type": leaf.name() }),
            };
            if let (Some(given), Value::Object(shown)) = (given, &mut shown) {
                match field.main() {
                    FieldType::Binary(_) => {
                        shown.extend(binary::shown(given));
                        shown.extend(shared::shown(given));
                    }
                    FieldType::Hll(_) => shown.extend(shared::shown(given)),
                    _ => shown.extend(given.clone()),
                }
            }
            if let Value::Object(shown) = &mut shown {
                semantic::show(options, &path, shown);
            }
            if let FieldType::Multi(_) = field {
                shown["fields"] = render_properties(field.fields(), &format!("{path}."), options);
            }
            (name.clone(), shown)
        })
        .collect();
    fields.into()
}
