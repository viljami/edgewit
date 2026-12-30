//! `POST /{index}/_clone/{target}`, `_split` and `_shrink` (ADR 0151): the request, and the new index it asks for. Its
//! documents are copied by the node that takes the request.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/clone/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/split/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/shrink-index/>

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{
    catalog::IndexMeta,
    create_body::raise_limits,
    error::{ErrorKind, IndexError},
    json_tree::{self, Field, Kind},
    routing::Placement,
    settings::{FOLLOWER_OF, IndexSettings, Level, ingestion},
    snapshot, suggest,
    template::body::flatten,
    units,
};

const SHARDS: &str = "index.number_of_shards";
const REPLICAS: &str = "index.number_of_replicas";
const ROUTING_SHARDS: &str = "index.number_of_routing_shards";
const PARTITION: &str = "index.routing_partition_size";
const SORT: &str = "index.sort.";
const READ_ONLY: &str = "index.blocks.read_only";
const WRITE: &str = "index.blocks.write";

/// Which of the three it is: how the new index's shards relate to the source's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// As many.
    Clone,
    /// A multiple.
    Split,
    /// A factor.
    Shrink,
}

/// The request's body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    action: Action,
    /// Flat, by `index.` key; `null` for the default instead of the source's.
    settings: BTreeMap<String, Value>,
    /// Whether they hold `index.number_of_shards` by its full name, the only one OpenSearch's checks know.
    names_shards: bool,
    aliases: Value,
    /// The largest a shard may be, in bytes.
    max_shard_size: Option<u64>,
}

impl Action {
    /// By the endpoint's name, such as `_clone`.
    #[must_use]
    pub fn of(endpoint: &str) -> Option<Self> {
        match endpoint {
            "_clone" => Some(Self::Clone),
            "_split" => Some(Self::Split),
            "_shrink" => Some(Self::Shrink),
            _ => None,
        }
    }

    /// As a task's description names it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Clone => "clone",
            Self::Split => "split",
            Self::Shrink => "shrink",
        }
    }

    /// Checks that `source` can become `shards` shards.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for the action.
    fn check(self, source: Placement, shards: u32) -> Result<(), IndexError> {
        let from = source.shards;
        let refused = match self {
            Self::Clone if shards != from => format!(
                "the number of target shards ({shards}) must be the same as the number of source shards ({from})"
            ),
            Self::Shrink if shards > from => format!(
                "the number of target shards [{shards}] must be less that the number of source shards [{from}]"
            ),
            Self::Shrink if !from.is_multiple_of(shards) => {
                format!("the number of source shards [{from}] must be a multiple of [{shards}]")
            }
            Self::Split if shards < from => format!(
                "the number of source shards [{from}] must be less that the number of target shards [{shards}]"
            ),
            Self::Split if !shards.is_multiple_of(from) => {
                format!("the number of source shards [{from}] must be a factor of [{shards}]")
            }
            // One shard splits into any number: all its documents are read anyway.
            Self::Split if from > 1 && !source.routing_shards.is_multiple_of(shards) => {
                let routing = source.routing_shards;
                return Err(IndexError::of(
                    ErrorKind::IllegalStateException,
                    format!(
                        "the number of routing shards [{routing}] must be a multiple of the target shards [{shards}]"
                    ),
                ));
            }
            _ => return Ok(()),
        };
        Err(IndexError::illegal_argument(refused))
    }
}

impl Request {
    /// Reads the body of `action` into the new index `target`; an empty one asks for nothing more.
    ///
    /// # Errors
    ///
    /// `parse_exception` for invalid JSON, `x_content_parse_exception` for an unknown key or a value of the wrong kind,
    /// `action_request_validation_exception` for what does not go together, and the errors of
    /// [`IndexSettings::parse`].
    pub fn parse(action: Action, target: &str, body: &[u8]) -> Result<Self, IndexError> {
        let mut request = Self {
            action,
            settings: BTreeMap::new(),
            names_shards: false,
            aliases: json!({}),
            max_shard_size: None,
        };
        let text = String::from_utf8_lossy(body);
        if !text.trim().is_empty() {
            let node = json_tree::parse(&text).map_err(IndexError::parse)?;
            let Some(fields) = node.fields() else {
                let what = format!("Expected START_OBJECT but was: {}", node.token());
                return Err(IndexError::x_content(node.pos, PARSER, &what, None));
            };
            for field in fields {
                request.read(field)?;
            }
        }
        request.validate(target)?;
        Ok(request)
    }

    fn read(&mut self, field: &Field) -> Result<(), IndexError> {
        let value = &field.value;
        match (field.name.as_str(), &value.kind) {
            ("settings", Kind::Object(_)) => {
                let settings = value.to_value();
                self.names_shards = settings.get(SHARDS).is_some()
                    || settings.pointer("/index/number_of_shards").is_some();
                self.settings = flatten(&settings);
            }
            ("aliases", Kind::Object(_)) => self.aliases = value.to_value(),
            ("max_shard_size", Kind::String(text)) => {
                self.max_shard_size = Some(units::bytes(text).ok_or_else(|| {
                    let cause = format!(
                        "failed to parse setting [max_shard_size] with value [{text}] as a size in bytes: unit is \
                         missing or unrecognized"
                    );
                    let what = "failed to parse field [max_shard_size]";
                    IndexError::x_content(value.pos, PARSER, what, Some(IndexError::parse(cause)))
                })?);
            }
            (name @ ("settings" | "aliases" | "max_shard_size"), _) => {
                let what = format!("{name} doesn't support values of type: {}", value.token());
                return Err(IndexError::x_content(value.pos, PARSER, &what, None));
            }
            (_, _) => {
                return Err(suggest::unknown_field(PARSER, field));
            }
        }
        Ok(())
    }

    fn validate(&self, target: &str) -> Result<(), IndexError> {
        let mut failures = Vec::new();
        if self.action == Action::Split && !self.names_shards {
            failures.push("index.number_of_shards is required for split operations".to_owned());
        }
        match self.max_shard_size {
            Some(_) if self.action != Action::Shrink => {
                failures.push("Unsupported parameter [max_shard_size]".to_owned());
            }
            Some(_) if self.names_shards => failures.push(
                "Cannot set max_shard_size and index.number_of_shards at the same time!".to_owned(),
            ),
            Some(0) => failures.push("max_shard_size must be greater than 0".to_owned()),
            _ => {}
        }
        if self.settings.keys().any(|key| key.starts_with(SORT)) {
            failures.push("can't override index sort when resizing an index".to_owned());
        }
        if self.settings.contains_key(PARTITION) {
            failures.push(
                "cannot provide a routing partition size value when resizing an index".to_owned(),
            );
        }
        for block in [READ_ONLY, "index.blocks.metadata"] {
            if is_on(self.settings.get(block)) {
                failures.push(format!(
                    "target index [{target}] will be blocked by [{block}=true], this will disable metadata writes and \
                     cause the shards to be unassigned"
                ));
            }
        }
        if !failures.is_empty() {
            return Err(IndexError::validations(&failures));
        }
        if self.settings.contains_key(ROUTING_SHARDS) {
            return Err(IndexError::illegal_argument(
                "cannot provide index.number_of_routing_shards on resize",
            ));
        }
        IndexSettings::parse(&json!(self.settings)).map(|_| ())
    }

    /// The create body of the new index `target`: what `source` has, but its aliases and number of replicas, with the
    /// request's settings and aliases over it. `bytes` is the size of the source's primary shards.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a number of shards the action cannot reach or a `read_only` block the new index
    /// would copy, `illegal_state_exception` while `source` takes writes, `cluster_block_exception` while a block hides
    /// its metadata, and the errors of `bytes`.
    pub fn create_body(
        &self,
        source: &IndexMeta,
        target: &str,
        bytes: impl FnOnce() -> Result<u64, IndexError>,
    ) -> Result<Value, IndexError> {
        source.settings.allow(&source.name, Level::MetadataRead)?;
        let placement = source.settings.placement();
        let shards = self.shards(placement.shards, bytes)?;
        self.action.check(placement, shards)?;

        let mut body = snapshot::create_body(source);
        let mut settings = flatten(&body["settings"]);
        for own in [REPLICAS, ROUTING_SHARDS, FOLLOWER_OF] {
            settings.remove(own);
        }
        // It would read the stream on its own, from another place than the source is at.
        settings.retain(|key, _| !key.starts_with(ingestion::PREFIX));
        let copied = is_on(settings.get(READ_ONLY));
        if copied && !self.settings.contains_key(READ_ONLY) {
            return Err(IndexError::illegal_argument(format!(
                "target index [{target}] will be blocked by [{READ_ONLY}=true] which is copied from the source index \
                 [{}], this will disable metadata writes and cause the shards to be unassigned",
                source.name
            )));
        }
        if !copied && !is_on(settings.get(WRITE)) {
            return Err(IndexError::of(
                ErrorKind::IllegalStateException,
                format!(
                    "index {} must block write operations to resize index. use \"{WRITE}=true\"",
                    source.name
                ),
            ));
        }
        settings.extend(self.settings.clone());
        settings.retain(|_, value| !value.is_null());
        settings.insert(SHARDS.to_owned(), shards.to_string().into());
        // The new index can be split as far as its source. One shard has no such limit.
        let routing = placement.routing_shards;
        if placement.shards > 1 && routing != Placement::new(shards).routing_shards {
            settings.insert(ROUTING_SHARDS.to_owned(), routing.to_string().into());
        }
        body["settings"] = json!(settings);
        body["aliases"] = self.aliases.clone();
        raise_limits(&mut body)?;
        Ok(body)
    }

    /// How many shards the new index gets from a source of `from`.
    fn shards(
        &self,
        from: u32,
        bytes: impl FnOnce() -> Result<u64, IndexError>,
    ) -> Result<u32, IndexError> {
        if let Some(max) = self.max_shard_size {
            let needed = bytes()?.div_ceil(max);
            let fits = |shards: &u32| from.is_multiple_of(*shards) && u64::from(*shards) >= needed;
            return Ok((1..=from).find(fits).unwrap_or(from));
        }
        let given = self.settings.get(SHARDS).and_then(Value::as_str);
        Ok(
            match (given.and_then(|text| text.parse().ok()), self.action) {
                (Some(shards), _) => shards,
                (None, Action::Shrink) => 1,
                (None, _) => from,
            },
        )
    }
}

/// The name OpenSearch's parse errors give the body's parser.
const PARSER: &str = "resize_request";

fn is_on(block: Option<&Value>) -> bool {
    block.and_then(Value::as_str) == Some("true")
}

#[cfg(test)]
mod tests;
