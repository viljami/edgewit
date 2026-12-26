//! Sizes as OpenSearch's `ByteSizeValue.parseBytesSizeValue` reads them for a setting: `-1`, `0`, or a whole number with
//! a unit, like `512mb` or `5g`, in any case.

use crate::{
    error::{ErrorKind, IndexError},
    java_number,
};

/// The units, longest first, and the bits that each shifts a number by.
const UNITS: [(&str, u32); 11] = [
    ("kb", 10),
    ("mb", 20),
    ("gb", 30),
    ("tb", 40),
    ("pb", 50),
    ("k", 10),
    ("m", 20),
    ("g", 30),
    ("t", 40),
    ("p", 50),
    ("b", 0),
];

/// The size `value` of the setting `name`, in bytes; `-1`, which most settings read as no limit, stays `-1`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` when `value` is not a size.
pub fn byte_size(name: &str, value: &str) -> Result<i64, IndexError> {
    let normalized = value.to_lowercase();
    let normalized = normalized.trim();
    let unread =
        format!("failed to parse setting [{name}] with value [{value}] as a size in bytes");
    let unit = UNITS.iter().find_map(|(unit, bits)| {
        let number = normalized.strip_suffix(unit)?;
        Some((number.trim(), *bits))
    });
    let Some((number, bits)) = unit else {
        return match normalized {
            "-1" => Ok(-1),
            "0" => Ok(0),
            _ => Err(refused(
                format!("{unread}: unit is missing or unrecognized"),
                None,
            )),
        };
    };
    let Ok(count) = number.parse::<i64>() else {
        let cause = IndexError::number_format(number);
        return Err(if bits == 0 {
            let why = format!("Failed to parse value [{value}] for setting [{name}]");
            IndexError::illegal_argument(why).with_caused_by(cause)
        } else if java_number::parse_double(number).is_some() {
            refused(
                format!(
                    "Failed to parse bytes value [{value}]. Fractional bytes values have been deprecated since Legacy \
                     6.2. Use non-fractional bytes values instead: found for setting [{name}]"
                ),
                Some(cause),
            )
        } else {
            refused(format!("failed to parse [{value}]"), Some(cause))
        });
    };
    let outside = |which: &str| {
        IndexError::illegal_argument(format!("Values {which} bytes are not supported: {value}"))
    };
    match count.checked_mul(1 << bits) {
        Some(size) if size >= -1 => Ok(size),
        _ if bits == 0 => Err(outside("less than -1")),
        _ if count < 0 => Err(refused(unread, Some(outside("less than -1")))),
        _ => {
            let most = format!("greater than {}", i64::MAX);
            Err(refused(unread, Some(outside(&most))))
        }
    }
}

/// OpenSearch's error of a setting around the `parse_exception` that says the same.
fn refused(why: String, cause: Option<IndexError>) -> IndexError {
    let parse = IndexError::of(ErrorKind::ParseException, why.clone());
    let parse = match cause {
        Some(cause) => parse.with_caused_by(cause),
        None => parse,
    };
    IndexError::illegal_argument(why).with_caused_by(parse)
}
