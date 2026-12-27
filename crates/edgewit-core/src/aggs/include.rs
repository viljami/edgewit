//! `include` and `exclude` of a `terms` aggregation: which values get a bucket, by a regular expression, by a list of
//! values, or by the partition their hash falls in.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/terms/>

use std::collections::BTreeSet;

use super::values::{Key, Typed, Val};
use crate::{
    error::{ErrorKind, IndexError},
    ip,
    json_tree::{Field, Kind, Node},
    search::{
        lucene_regex::{ALL, Regex},
        slice::murmur3,
    },
    settings::Limits,
};

/// The seed OpenSearch hashes texts with to tell their partition.
const SEED: u32 = 31;

/// `include` and `exclude` as the request has them.
#[derive(Debug, Clone, PartialEq)]
pub enum IncludeExclude {
    Regex {
        include: Option<String>,
        exclude: Option<String>,
    },
    Set {
        include: Option<Vec<String>>,
        exclude: Option<Vec<String>>,
    },
    Partition {
        partition: i64,
        of: i64,
    },
}

/// Adds `field`, an `include` or an `exclude` of an aggregation of type `name`, to `given`, the other one if it came first.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for a value of another type, a bad partition, and two that do not go together.
pub fn parse(
    name: &str,
    given: Option<IncludeExclude>,
    field: &Field,
) -> Result<Option<IncludeExclude>, IndexError> {
    let is_include = field.name == "include";
    let part = match &field.value.kind {
        Kind::String(regex) => IncludeExclude::Regex {
            include: is_include.then(|| regex.clone()),
            exclude: (!is_include).then(|| regex.clone()),
        },
        Kind::Array(items) => {
            let values = values(name, field, items)?;
            IncludeExclude::Set {
                include: is_include.then(|| values.clone()),
                exclude: (!is_include).then_some(values),
            }
        }
        Kind::Object(fields) if is_include => partition(name, field, fields)?,
        _ => {
            let what = format!(
                "{} doesn't support values of type: {}",
                field.name,
                field.value.token()
            );
            return Err(IndexError::x_content(field.value.pos, name, &what, None));
        }
    };
    let Some(given) = given else {
        return Ok(Some(part));
    };
    let (include, exclude) = if is_include {
        (part, given)
    } else {
        (given, part)
    };
    let at = match field.value.kind {
        Kind::String(_) => field.value.pos,
        _ => field.value.end,
    };
    merge(include, exclude)
        .map(Some)
        .map_err(|why| refused(name, field, at, IndexError::illegal_argument(why)))
}

fn merge(include: IncludeExclude, exclude: IncludeExclude) -> Result<IncludeExclude, String> {
    use IncludeExclude::{Partition, Regex, Set};
    Ok(match (include, exclude) {
        (Partition { .. }, _) => {
            return Err(
                "Cannot specify any excludes when using a partition-based include".to_owned(),
            );
        }
        (Regex { include, .. }, Regex { exclude, .. }) => Regex { include, exclude },
        (Set { include, .. }, Set { exclude, .. }) => Set { include, exclude },
        (include, _) => {
            let (one, other) = match include {
                Regex { .. } => ("regex", "set"),
                _ => ("set", "regex"),
            };
            return Err(format!(
                "Cannot mix a {one}-based include with a {other}-based method"
            ));
        }
    })
}

fn refused(name: &str, field: &Field, at: crate::json_tree::Pos, cause: IndexError) -> IndexError {
    let what = format!("failed to parse field [{}]", field.name);
    IndexError::x_content(at, name, &what, Some(cause))
}

fn values(name: &str, field: &Field, items: &[Node]) -> Result<Vec<String>, IndexError> {
    let text = |item: &Node| match &item.kind {
        Kind::String(text) => Ok(text.clone()),
        Kind::Number(_) | Kind::Bool(_) => Ok(item.to_value().to_string()),
        _ => {
            let cause = IndexError::of(
                ErrorKind::ParseException,
                "Array elements in include/exclude clauses should be string values",
            );
            Err(refused(name, field, item.pos, cause.clone()).rooted_in(cause))
        }
    };
    items.iter().map(text).collect()
}

fn partition(name: &str, field: &Field, fields: &[Field]) -> Result<IncludeExclude, IndexError> {
    let (mut partition, mut of) = (None, None);
    for part in fields {
        let place = match part.name.as_str() {
            "partition" => &mut partition,
            "num_partitions" => &mut of,
            other => {
                let cause = IndexError::of(
                    ErrorKind::ParseException,
                    format!("Unknown parameter in Include/Exclude clause: {other}"),
                );
                return Err(refused(name, field, part.value.pos, cause.clone()).rooted_in(cause));
            }
        };
        *place = match &part.value.kind {
            Kind::Number(number) => number.as_i64(),
            Kind::String(text) => text.parse().ok(),
            _ => None,
        };
        if place.is_none() {
            return Err(super::body::invalid(name, field));
        }
    }
    let missing = |part| {
        let why = format!("Missing [{part}] parameter for partition-based include");
        refused(
            name,
            field,
            field.value.end,
            IndexError::illegal_argument(why),
        )
    };
    let partition = partition.ok_or_else(|| missing("partition"))?;
    let of = of.ok_or_else(|| missing("num_partitions"))?;
    if !(0..of).contains(&partition) {
        let why = format!("Partition must be >=0 and < numPartition which is {of}");
        return Err(refused(
            name,
            field,
            field.value.end,
            IndexError::illegal_argument(why),
        ));
    }
    Ok(IncludeExclude::Partition { partition, of })
}

impl IncludeExclude {
    /// Refuses a regular expression longer than the index allows.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception`.
    pub fn check_length(&self, limits: &Limits) -> Result<(), IndexError> {
        let Self::Regex { include, exclude } = self else {
            return Ok(());
        };
        let limit = limits.max_regex();
        for regex in [include, exclude].into_iter().flatten() {
            let length = regex.encode_utf16().count();
            if length > limit {
                return Err(IndexError::illegal_argument(format!(
                    "The length of regex [{length}] used in the request has exceeded the allowed maximum of [{limit}]. \
                     This maximum can be set by changing the [index.max_regex_length] index level setting."
                )));
            }
        }
        Ok(())
    }

    /// Which values of a field `typed` the aggregation `name` takes.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a regular expression on a field that is no text or is malformed, and for a value the field
    /// cannot hold.
    pub fn on(&self, name: &str, typed: &Typed) -> Result<Accept, IndexError> {
        match self {
            Self::Regex { include, exclude } => {
                let only = match typed {
                    Typed::Keyword | Typed::Written | Typed::Unmapped | Typed::GeoPoint => None,
                    Typed::Ip => Some("Use an array of values for include/exclude clauses"),
                    _ => Some(
                        "Use an array of numeric values for include/exclude clauses used to filter numeric fields",
                    ),
                };
                if let Some(instead) = only {
                    return Err(IndexError::of(
                        ErrorKind::AggregationExecutionException,
                        format!(
                            "Aggregation [{name}] cannot support regular expression style include/exclude settings as \
                             they can only be applied to string fields. {instead}"
                        ),
                    ));
                }
                let compiled = |regex: &Option<String>| {
                    regex
                        .as_ref()
                        .map(|regex| {
                            Regex::new(regex, ALL, false).map_err(IndexError::illegal_argument)
                        })
                        .transpose()
                };
                Ok(Accept::Regex {
                    include: compiled(include)?,
                    exclude: compiled(exclude)?,
                })
            }
            Self::Set { include, exclude } => {
                let keys = |values: &Option<Vec<String>>| {
                    let keys = |values: &Vec<String>| {
                        values.iter().map(|value| key(typed, value)).collect()
                    };
                    values.as_ref().map(keys).transpose()
                };
                // On numbers OpenSearch takes an empty list for none.
                let is_text = matches!(typed, Typed::Keyword | Typed::Written | Typed::Ip);
                let given = |keys: &BTreeSet<Key>| is_text || !keys.is_empty();
                Ok(Accept::Set {
                    include: keys(include)?.filter(given),
                    exclude: keys(exclude)?.filter(given),
                })
            }
            Self::Partition { partition, of } => Ok(Accept::Partition {
                partition: *partition,
                of: *of,
                ips: *typed == Typed::Ip,
            }),
        }
    }
}

/// The bucket `text` names in a field `typed`: a fraction names the whole number below it, as OpenSearch reads one.
fn key(typed: &Typed, text: &str) -> Result<Key, IndexError> {
    let value = serde_json::Value::from(text);
    let read = match typed.read(&value) {
        Some(Val::Float(f)) if *typed == Typed::Integer => Some(Val::Int(super::values::to_i64(f))),
        read => read,
    };
    match read {
        Some(read) => Ok(read.key()),
        None => Err(typed
            .unreadable(&value)
            .unwrap_or_else(|| IndexError::number_format(text))),
    }
}

/// Which values get a bucket.
#[derive(Debug, Clone, PartialEq)]
pub enum Accept {
    Regex {
        include: Option<Regex>,
        exclude: Option<Regex>,
    },
    Set {
        include: Option<BTreeSet<Key>>,
        exclude: Option<BTreeSet<Key>>,
    },
    Partition {
        partition: i64,
        of: i64,
        /// Whether texts are addresses, hashed by their bytes.
        ips: bool,
    },
}

impl Accept {
    #[must_use]
    pub fn takes(&self, key: &Key) -> bool {
        match (self, key) {
            (Self::Regex { include, exclude }, Key::Text(text)) => {
                include.as_ref().is_none_or(|regex| regex.is_match(text))
                    && !exclude.as_ref().is_some_and(|regex| regex.is_match(text))
            }
            (Self::Regex { .. }, _) => false,
            (Self::Set { include, exclude }, key) => {
                include.as_ref().is_none_or(|keys| keys.contains(key))
                    && !exclude.as_ref().is_some_and(|keys| keys.contains(key))
            }
            (Self::Partition { partition, of, ips }, key) => {
                hash(key, *ips).rem_euclid(*of) == *partition
            }
        }
    }
}

/// The hash of a value that OpenSearch tells its partition by.
fn hash(key: &Key, is_ip: bool) -> i64 {
    match key {
        Key::Text(text) => match is_ip.then(|| ip::octets(text)).flatten() {
            Some(octets) => murmur3(&octets, SEED).into(),
            None => murmur3(text.as_bytes(), SEED).into(),
        },
        Key::Nothing => 0,
        Key::Long(n) => mix(*n),
        Key::Big(n) => mix(n.cast_signed()),
        Key::Double(x) => {
            // `NumericUtils.doubleToSortableLong`.
            let bits = x.to_bits().cast_signed();
            mix(bits ^ ((bits >> 63) & i64::MAX))
        }
    }
}

/// `BitMixer.mix64`.
fn mix(n: i64) -> i64 {
    let z = n.cast_unsigned();
    let z = (z ^ (z >> 32)).wrapping_mul(0x4cd6_944c_5cc2_0b6d);
    let z = (z ^ (z >> 29)).wrapping_mul(0xfc12_c5b1_9d32_59e9);
    (z ^ (z >> 32)).cast_signed()
}

#[cfg(test)]
mod tests;
