//! `ip_range`: buckets of addresses between two bounds, or in a block.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/ip-range/>

use serde_json::{Map, Value};

use super::{
    body::{flag, invalid_at, objects, unknown},
    request::AggKind,
    values::Val,
};
use crate::{
    error::IndexError,
    ip,
    json_tree::{Field, Kind, Node},
};

const NAME: &str = "ip_range";

#[derive(Debug, Clone, PartialEq)]
pub struct IpRanges {
    /// In the order they show.
    pub ranges: Vec<IpRange>,
    pub keyed: bool,
}

/// The addresses from `from` on and before `to`, in their indexed form ([`crate::ip`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct IpRange {
    key: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
}

/// The parameters in `fields`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown or invalid one.
pub(super) fn parse(fields: &[&Field]) -> Result<AggKind, IndexError> {
    let (mut ranges, mut keyed) = (Vec::new(), false);
    for field in fields {
        match field.name.as_str() {
            "ranges" => {
                for item in objects(NAME, field)? {
                    ranges.push(range(field, item)?);
                }
            }
            "keyed" => keyed = flag(NAME, field)?,
            _ => return Err(unknown(NAME, field)),
        }
    }
    // No lower bound comes first, and no upper bound last.
    ranges.sort_by(|a, b| {
        let last = |to: &IpRange| (to.to.is_none(), to.to.clone());
        a.from.cmp(&b.from).then_with(|| last(a).cmp(&last(b)))
    });
    Ok(AggKind::IpRange(IpRanges { ranges, keyed }))
}

fn range(field: &Field, item: &Node) -> Result<IpRange, IndexError> {
    let Some(parts) = item.fields() else {
        let why = format!("[ranges] must contain objects, but hit a {}", item.token());
        return Err(invalid_at(NAME, field, item.pos, why));
    };
    let (mut range, mut mask) = (IpRange::default(), None);
    let refused = |cause| super::body::refused(NAME, field, item.end, cause);
    for part in parts {
        let text = match &part.value.kind {
            Kind::Null => None,
            _ => Some(part.value.as_text()),
        };
        match part.name.as_str() {
            "key" => range.key = text,
            "from" => range.from = text,
            "to" => range.to = text,
            "mask" => mask = text,
            name => {
                let why = format!("Unexpected ip range parameter: [{name}]");
                return Err(invalid_at(NAME, field, part.value.pos, why));
            }
        }
    }
    if let Some(mask) = mask {
        let (from, to) = block(&mask).map_err(refused)?;
        let key = Some(range.key.unwrap_or(mask));
        return Ok(IpRange { key, from, to });
    }
    let encoded = |text: Option<String>| text.map(|text| address(&text)).transpose();
    Ok(IpRange {
        key: range.key,
        from: encoded(range.from).map_err(refused)?,
        to: encoded(range.to).map_err(refused)?,
    })
}

fn address(text: &str) -> Result<String, IndexError> {
    ip::encode(text).ok_or_else(|| {
        IndexError::illegal_argument(format!("'{text}' is not an IP string literal."))
    })
}

type Bounds = (Option<String>, Option<String>);

/// The bounds of the block `mask`: none where it reaches the first or the last address there is.
fn block(mask: &str) -> Result<Bounds, IndexError> {
    let parts: Vec<&str> = mask.split('/').collect();
    let [first, prefix] = parts[..] else {
        return Err(IndexError::illegal_argument(format!(
            "Expected [ip/prefix] but was [{mask}]"
        )));
    };
    address(first)?;
    let length: i32 = prefix
        .parse()
        .map_err(|_| IndexError::number_format(prefix))?;
    let (from, last) = ip::cidr(mask).ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "Illegal prefix length [{length}] in [{mask}]. Must be 0-32 for IPv4 ranges, 0-128 for IPv6 ranges"
        ))
    })?;
    let from = Some(from).filter(|from| from.bytes().any(|digit| digit != b'0'));
    Ok((from, ip::next(&last)))
}

impl IpRanges {
    /// Whether one of `values` is in the range at `place`.
    #[must_use]
    pub fn takes(&self, place: usize, values: &[Val]) -> bool {
        let Some(range) = self.ranges.get(place) else {
            return false;
        };
        values.iter().any(|value| match value {
            Val::Text(text) => {
                range.from.as_ref().is_none_or(|from| **text >= **from)
                    && range.to.as_ref().is_none_or(|to| **text < **to)
            }
            _ => false,
        })
    }

    /// The key of each range, and its bounds as they show.
    pub fn shown(&self) -> impl Iterator<Item = (String, Map<String, Value>)> {
        self.ranges.iter().map(|range| {
            let text = |bound: &Option<String>| bound.as_deref().and_then(ip::decode);
            let (from, to) = (text(&range.from), text(&range.to));
            let key = range.key.clone().unwrap_or_else(|| {
                let or_any = |bound: &Option<String>| bound.clone().unwrap_or_else(|| "*".into());
                format!("{}-{}", or_any(&from), or_any(&to))
            });
            let bounds = [("from", from), ("to", to)]
                .into_iter()
                .filter_map(|(name, bound)| Some((name.to_owned(), bound?.into())));
            (key, bounds.collect())
        })
    }
}

#[cfg(test)]
mod tests;
