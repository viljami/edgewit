//! What OpenSearch refuses of the settings of a stream.

use super::{
    ALL_ACTIVE, DECODER, DECODER_SETTINGS, ERROR_STRATEGY, Ingestion, LAG_INTERVAL, MAPPER,
    MAPPER_SETTINGS, MAX_BATCH, PARAM, POLL_TIMEOUT, PREFIX, QUEUE, RESET, RESET_VALUE, THREADS,
    TYPE, WARMUP_LAG, WARMUP_TIMEOUT, secure,
};
use crate::{
    error::IndexError,
    settings::{at_least, boolean, time::positive_time, whole},
    units,
};

/// The kinds of streams that there are.
const SOURCES: [&str; 2] = ["KAFKA", "KINESIS"];

const MAPPERS: [&str; 3] = ["default", "raw_payload", "field_mapping"];
const XCONTENT: &str = "xcontent";

const MOST_QUEUED: u32 = 100_000;

pub const ID_FIELD: &str = "id_field";
pub const VERSION_FIELD: &str = "version_field";
pub const OP_TYPE_FIELD: &str = "op_type_field";
pub const DELETE_VALUE: &str = "op_type_field.delete_value";
pub const CREATE_VALUE: &str = "op_type_field.create_value";
const FIELDS: [&str; 5] = [
    CREATE_VALUE,
    OP_TYPE_FIELD,
    ID_FIELD,
    DELETE_VALUE,
    VERSION_FIELD,
];

/// Checks the `value` of the setting `key`, whose own name is `name`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn value(key: &str, name: &str, value: &str) -> Result<(), IndexError> {
    let is_one = |of: &[&str]| of.iter().any(|one| one.eq_ignore_ascii_case(value));
    let refused = |why: String| Err(IndexError::illegal_argument(why));
    match name {
        RESET if !is_one(&["latest", "earliest"]) && !needs_value(value) => {
            refused(format!("Invalid value for {key} [{value}]"))
        }
        ERROR_STRATEGY if !is_one(&["drop", "block"]) => {
            let class = "org.opensearch.indices.pollingingest.IngestionErrorStrategy.ErrorStrategy";
            let cause = format!("No enum constant {class}.{}", value.to_uppercase());
            let why = format!("Invalid ingestion errorStrategy: {value}");
            Err(IndexError::illegal_argument(why)
                .with_caused_by(IndexError::illegal_argument(cause)))
        }
        MAX_BATCH | WARMUP_LAG => whole::<i64, i64>(key, value, 0).map(drop),
        POLL_TIMEOUT => at_least(key, value, 0).map(drop),
        THREADS => at_least(key, value, 1).map(drop),
        QUEUE if at_least(key, value, 1)? > MOST_QUEUED => refused(format!(
            "Failed to parse value [{value}] for setting [{key}] must be <= {MOST_QUEUED}"
        )),
        LAG_INTERVAL => positive_time(key, value).map(drop),
        WARMUP_TIMEOUT => units::time_value(key, value).map(drop),
        MAPPER if !is_one(&MAPPERS) => refused(format!(
            "Unknown ingestion mapper type: {value}. Valid values are: {}",
            MAPPERS.join(", ")
        )),
        ALL_ACTIVE => boolean(value).map(drop),
        _ if name
            .strip_prefix(PARAM)
            .is_some_and(|param| !secure::is_supported(param, value)) =>
        {
            refused(format!("Edgewit does not support this value of [{key}]"))
        }
        _ => Ok(()),
    }
}

/// Whether the reset `value` needs an offset or a time.
fn needs_value(value: &str) -> bool {
    ["reset_by_offset", "reset_by_timestamp"]
        .iter()
        .any(|reset| reset.eq_ignore_ascii_case(value))
}

/// Checks the settings of a new index together.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn together(given: &Ingestion, segment_replication: bool) -> Result<(), IndexError> {
    let refused = |why: String| Err(IndexError::illegal_argument(why));
    let is_all_active = given.get(ALL_ACTIVE) == Some("true");
    if given.is_on() && is_all_active == segment_replication {
        let (kind, is) = if is_all_active {
            ("SEGMENT", "is")
        } else {
            ("DOCUMENT", "is not")
        };
        return refused(format!(
            "Replication type {kind} is not supported in pull-based ingestion when {PREFIX}{ALL_ACTIVE} {is} enabled"
        ));
    }
    if given.get(RESET).is_some_and(needs_value)
        && given.get(RESET_VALUE).unwrap_or_default().is_empty()
    {
        return refused(format!(
            "Setting {PREFIX}{RESET_VALUE} should be set when resetting consumer position"
        ));
    }
    mapper(given)?;
    if !given.is_on() {
        return Ok(());
    }
    let kind = given.get(TYPE).unwrap_or_default().to_uppercase();
    if !SOURCES.contains(&kind.as_str()) {
        return refused(format!(
            "No factory found for ingestion source type [{kind}]"
        ));
    }
    let decoder = given.get(DECODER).unwrap_or(XCONTENT);
    if decoder != XCONTENT {
        return refused(format!(
            "No ingestion payload decoder registered for type [{decoder}]. Available types: [{XCONTENT}]"
        ));
    }
    let settings: Vec<&str> = given
        .under(DECODER_SETTINGS)
        .map(|(name, _)| name)
        .collect();
    if !settings.is_empty() {
        return refused(format!(
            "The [{XCONTENT}] decoder does not accept decoder_settings, but found: [{}]",
            settings.join(", ")
        ));
    }
    // A restored index comes without its secrets, and waits for them.
    match given.secure() {
        Err(why) if !given.lacks_secret() => refused(why),
        _ => Ok(()),
    }
}

/// Checks the settings of the mapper.
fn mapper(given: &Ingestion) -> Result<(), IndexError> {
    let refused = |why: String| Err(IndexError::illegal_argument(why));
    let kind = given.mapper().to_lowercase();
    let mut names = given.under(MAPPER_SETTINGS).map(|(name, _)| name);
    if kind != "field_mapping" {
        return match names.next() {
            Some(_) => refused(format!(
                "mapper_settings are not supported for mapper_type [{kind}]"
            )),
            None => Ok(()),
        };
    }
    if let Some(unknown) = names.find(|name| !FIELDS.contains(name)) {
        return refused(format!(
            "unknown mapper_settings key [{unknown}] for mapper_type [{kind}]. Valid keys are: [{}]",
            FIELDS.join(", ")
        ));
    }
    let delete = given.mapper_setting(DELETE_VALUE);
    let create = given.mapper_setting(CREATE_VALUE);
    if delete.or(create).is_some() && given.mapper_setting(OP_TYPE_FIELD).is_none() {
        return refused(
            "op_type_field.delete_value or op_type_field.create_value requires op_type_field to be configured"
                .to_owned(),
        );
    }
    match (delete, create) {
        (Some(delete), Some(create)) if delete == create => refused(format!(
            "op_type_field.delete_value [{delete}] and op_type_field.create_value [{create}] cannot be the same"
        )),
        _ => Ok(()),
    }
}
