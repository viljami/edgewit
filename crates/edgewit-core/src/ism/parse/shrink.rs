//! The body of the action `shrink` (ADR 0306), with the index-management plugin's messages.

use serde_json::{Map, Value, json};

use super::{ActionKind, bodies, invalid, invalid_field};
use crate::{
    alias::Alias,
    error::IndexError,
    ism::shrink::{Shards, Shrink},
    json_tree::{Kind, Node, Pos},
    search::{given, params::text},
    units::parsed_size,
};

/// An alias of the copy and its settings.
type Named = (String, Map<String, Value>);

pub(super) fn read(body: &Node) -> Result<ActionKind, IndexError> {
    let (mut count, mut size, mut share) = (None, None, None);
    let (mut target, mut aliases, mut switches, mut force_unsafe) = (None, None, false, None);
    for field in bodies::object(body)? {
        let value = &field.value;
        match field.name.as_str() {
            "num_new_shards" => count = Some(given::int(value)?),
            "max_shard_size" => size = Some(parsed_size("max_shard_size", &text(value)?)?),
            "percentage_of_source_shards" => share = Some(given::double(value)?),
            "target_index_name_template" => {
                let other = "Target index name template must be a mustache script";
                target = Some(bodies::read_template(value, other)?);
            }
            "aliases" if matches!(value.kind, Kind::Null) => {}
            "aliases" => {
                let read = bodies::list(value)?.iter().map(alias);
                aliases = Some(read.collect::<Result<Vec<_>, _>>()?);
            }
            "switch_aliases" => switches = given::flag(value)?,
            "force_unsafe" => force_unsafe = Some(given::flag(value)?),
            key => return Err(invalid_field(key, "ShrinkAction")),
        }
    }
    let shards = match (count, size, share) {
        (Some(count), None, None) => match u32::try_from(count) {
            Ok(count) if count > 0 => Shards::Count(count),
            _ => {
                let small = "Shrink action numNewShards must be greater than 0.";
                return Err(invalid(small));
            }
        },
        (None, Some(size), None) => match u64::try_from(size) {
            Ok(size) if size > 0 => Shards::Size(size),
            _ => {
                let small = "Shrink action maxShardSize must be greater than 0.";
                return Err(invalid(small));
            }
        },
        (None, None, Some(share)) if share > 0.0 && share < 1.0 => Shards::Share(share),
        (None, None, Some(_)) => {
            return Err(invalid(
                "Percentage of source shards must be between 0.0 and 1.0 exclusively",
            ));
        }
        _ => {
            return Err(invalid(
                "Exactly one option specifying the number of shards to shrink to must be used.",
            ));
        }
    };
    Ok(ActionKind::Shrink(Shrink {
        shards,
        target,
        aliases,
        switches,
        force_unsafe,
    }))
}

/// One alias: an object of its name and its settings, of which OpenSearch passes over those it does not know.
fn alias(node: &Node) -> Result<Named, IndexError> {
    let expected = |token: &str, found: &str, pos: Pos| {
        let what = format!(
            "Failed to parse object: expecting token of type [{token}] but found [{found}]"
        );
        IndexError::parsing(what, pos)
    };
    // The parser is one token further.
    let next = Pos {
        col: node.end.col + 1,
        ..node.end
    };
    let Some(fields) = node.fields() else {
        return Err(expected("FIELD_NAME", "END_ARRAY", next));
    };
    let (field, others) = fields
        .split_first()
        .ok_or_else(|| expected("FIELD_NAME", "END_OBJECT", node.closes()))?;
    if let Some(other) = others.first() {
        return Err(expected("END_OBJECT", "FIELD_NAME", other.pos));
    }
    let mut settings = Map::new();
    for setting in bodies::object(&field.value)? {
        let (key, value) = (setting.name.as_str(), &setting.value);
        let is_read = matches!(
            (key, &value.kind),
            ("filter", Kind::Object(_))
                | ("is_write_index" | "is_hidden", Kind::Bool(_))
                | (
                    "routing" | "index_routing" | "search_routing",
                    Kind::String(_)
                )
        );
        if is_read {
            settings.insert(key.to_owned(), value.to_value());
        }
    }
    // What Edgewit cannot do shows at once.
    if let Some(hidden) = settings.get("is_hidden") {
        let hidden = [("is_hidden".to_owned(), json!(hidden))];
        Alias::of(std::slice::from_ref(&field.name), &hidden)?;
    }
    Ok((field.name.clone(), settings))
}
