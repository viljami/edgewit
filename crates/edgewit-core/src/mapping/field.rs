//! One field of a mapping body: its type and the parameters that its type has.

use serde_json::{Map, Value};

use super::{
    FieldType, Options, Properties, alias, binary, constant, date, feature, flat, given, hll, join,
    malformed, multi, nesting, normalizer, options, parse_properties, plane, scaled, semantic,
    sparse, text, token_count, types, typing, version, wildcard,
};
use crate::{analysis::params, error::IndexError, geo::shape::Surface};

/// The type that `params` give the field at `path`, without its other parameters.
fn field_type(
    name: &str,
    path: &str,
    params: &Map<String, Value>,
    options: &mut Options,
) -> Result<FieldType, IndexError> {
    Ok(match params.get("type") {
        None if params.contains_key("properties")
            || params.contains_key("dynamic")
            || params.contains_key("enabled") =>
        {
            FieldType::Object(Properties::new())
        }
        None => {
            return Err(IndexError::mapper_parsing(format!(
                "No type specified for field [{name}]"
            )));
        }
        Some(kind) => {
            let kind = kind
                .as_str()
                .map_or_else(|| kind.to_string(), str::to_owned);
            if kind == nesting::NESTED {
                nesting::mark(options, path);
                FieldType::Object(Properties::new())
            } else if let Some(field) = wildcard::mark(options, path, &kind) {
                field
            } else {
                FieldType::named(&kind).ok_or_else(|| types::unsupported(&kind, name))?
            }
        }
    })
}

/// One field at `path`: its `type` (an object when only `properties` is given) and the parameters its type has.
pub(super) fn parse_field(
    name: &str,
    path: &str,
    value: &Value,
    options: &mut Options,
) -> Result<FieldType, IndexError> {
    let params = value.as_object().ok_or_else(|| {
        IndexError::mapper_parsing(format!(
            "Expected map for property [fields] on field [{name}] but got a class java.lang.String"
        ))
    })?;
    if let Some(kind) = params.get("type")
        && params::text(kind) == alias::ALIAS
    {
        return alias::parse(name, params);
    }
    if params.get("type").and_then(Value::as_str) == Some(semantic::SEMANTIC) {
        return semantic::parse(name, path, params, options);
    }
    let mut field = field_type(name, path, params, options)?;
    if let FieldType::FlatObject = field {
        flat::read(options, path, name, params)?;
        return Ok(field);
    }
    if constant::is_marked(options, path) {
        constant::read(options, path, name, params)?;
        return Ok(field);
    }
    if join::is_marked(options, path) {
        join::read(options, path, name, params)?;
        return Ok(field);
    }
    if let FieldType::Percolator = field
        && params.len() > 1
    {
        return Err(options::unsupported(name, params, &["type"]));
    }
    let mut fields = Properties::new();
    for (param, value) in params {
        let known = match (param.as_str(), &mut field) {
            (multi::PARAM, field)
                if !matches!(field, FieldType::Object(_) | FieldType::Text(_)) =>
            {
                fields = multi::parse(value, path, options)?;
                true
            }
            (param, field) => set_param(field, (name, path), param, value, options)?,
        };
        if !known && matches!(field, FieldType::Object(_)) {
            return Err(options::unsupported(
                name,
                params,
                &[
                    "type",
                    "properties",
                    "dynamic",
                    "enabled",
                    nesting::IN_PARENT,
                    nesting::IN_ROOT,
                ],
            ));
        }
        if !known {
            if let FieldType::GeoPoint | FieldType::XyPoint = field {
                let given = Map::from_iter([(param.clone(), value.clone())]);
                return Err(options::unsupported(name, &given, &[]));
            }
            let kind = wildcard::name_of(options, path, &field);
            return Err(options::unknown(param, name, kind));
        }
    }
    if let FieldType::Knn(field) = &field {
        field.check(name)?;
    }
    if matches!(field, FieldType::ScaledFloat(_)) && !params.contains_key("scaling_factor") {
        return Err(IndexError::illegal_argument(
            "Field [scaling_factor] is required",
        ));
    }
    if let FieldType::Binary(kept) = &mut field {
        *kept = binary::settle(options, path);
    }
    if let FieldType::SparseVector = field {
        sparse::check(options, path)?;
    }
    if let FieldType::Hll(_) = field {
        hll::settle(options, path)?;
    }
    token_count::check(options, path, name)?;
    date::settle(&mut field, path, options);
    typing::settle(&mut field, path, options)?;
    if fields.is_empty() {
        text::checked(field, path, options)
    } else {
        Ok(field.with_fields(fields))
    }
}

/// Sets the parameter `param` of the `field` with this name and path; `false` when its type does not have it.
fn set_param(
    field: &mut FieldType,
    (name, path): (&str, &str),
    param: &str,
    value: &Value,
    options: &mut Options,
) -> Result<bool, IndexError> {
    Ok(match (param, &mut *field) {
        ("type", _) => true,
        ("ignore_above", field)
            if !matches!(
                field,
                FieldType::Keyword
                    | FieldType::Object(_)
                    | FieldType::GeoShape(_)
                    | FieldType::XyShape(_)
            ) =>
        {
            false
        }
        _ if token_count::is_marked(options, path) => {
            token_count::set(options, path, name, param, value)?
        }
        _ if version::is_marked(options, path) => version::set(options, path, name, param, value)?,
        (_, field) if plane::is_passed(field, param) => {
            if value.is_null() {
                return Err(given::null(param, name, field.name()));
            }
            true
        }
        (_, FieldType::Hll(precision)) => hll::set(options, path, (name, precision), param, value)?,
        (_, field) if feature::is_feature(field) => {
            feature::set(options, path, (name, field), param, value)?
        }
        (_, field)
            if !matches!(field, FieldType::Object(_))
                && given::set(options, path, (name, field), param, value)? =>
        {
            true
        }
        ("properties", FieldType::Object(properties)) => {
            *properties = parse_properties(value, &format!("{path}."), options)?;
            true
        }
        (_, FieldType::Object(_)) => options::object_param(options, path, param, value)?,
        ("scaling_factor", FieldType::ScaledFloat(factor)) => {
            *factor = scaled::factor(name, value)?;
            true
        }
        ("format" | "locale", FieldType::Range(ends)) if !matches!(**ends, FieldType::Date(_)) => {
            date::of_no_date(name, param, value)?
        }
        ("format", FieldType::Range(ends)) => {
            **ends = FieldType::Date(date::format(name, "", value)?);
            true
        }
        ("locale", FieldType::Range(_)) => date::locale(options, path, value)?,
        ("format", FieldType::Date(format) | FieldType::DateNanos(format)) => {
            let named = format!("Error parsing [format] on field [{name}]: ");
            *format = date::format(name, &named, value)?;
            true
        }
        ("print_format", FieldType::Date(_) | FieldType::DateNanos(_)) => {
            options::print_format(options, path, name, value)?
        }
        ("locale", FieldType::Date(_) | FieldType::DateNanos(_)) => {
            date::locale(options, path, value)?
        }
        (_, FieldType::Text(text)) => {
            text.set(param, value, path, options)?
                || options::leaf_param(options, path, param, value)?
        }
        (_, FieldType::Binary(_)) => binary::set(options, path, param, value)?,
        (_, FieldType::Completion(field)) => field.set(param, value, path)?,
        (_, FieldType::GeoShape(field)) => field
            .set(options, (name, path), param, value, Surface::Globe)
            .map(|()| true)?,
        (_, FieldType::XyShape(field)) => field
            .set(options, (name, path), param, value, Surface::Plane)
            .map(|()| true)?,
        (_, FieldType::XyPoint) => plane::set(options, (name, path), param, value)?,
        (_, FieldType::Keyword) if wildcard::is_marked(options, path) => {
            wildcard::set(options, path, name, param, value)?
        }
        (_, FieldType::Knn(field)) => field.set((param, value), name, (options, path))?,
        (_, FieldType::Keyword) => {
            normalizer::set(options, path, name, param, value)?
                || options::leaf_param(options, path, param, value)?
        }
        _ => {
            malformed::set(options, path, (name, field), param, value)?
                || options::leaf_param(options, path, param, value)?
        }
    })
}

#[cfg(test)]
mod tests;
