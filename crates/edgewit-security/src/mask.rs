//! Field masking (`masked_fields`), as OpenSearch's security plugin applies it: a string value of a masked field is
//! shown hashed, or rewritten by regular expressions, instead of as it is. An entry is `field` (the default hash),
//! `field::algorithm` (a message digest named as Java names it, such as `SHA-256`), or
//! `field::/regex/::replacement`, with any number of regex and replacement pairs. `field` is a pattern
//! ([`Pattern`]) matched against the dotted name of each value, with `.keyword` taken off.
//! <https://docs.opensearch.org/latest/security/access-control/field-masking/>
//!
//! The default hash is `BLAKE2b` with a 32-byte digest, salted with the first 16 bytes of
//! `plugins.security.compliance.salt`, as lowercase hex; `BLAKE2B_LEGACY_DEFAULT` as the default algorithm puts the
//! salt in the personalization instead, as the plugin's versions before 2.x did. A message digest is not salted.

pub mod blake2b;

use md5::Md5;
use regex::Regex;
use sha1::Sha1;
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512, Sha512_224, Sha512_256};
use sha3::{Sha3_224, Sha3_256, Sha3_384, Sha3_512};

use crate::pattern::Pattern;

/// `plugins.security.compliance.salt`'s default, which OpenSearch ships and warns about.
pub const DEFAULT_SALT: &str = "e1ukloTsQlOgPquJ";

/// The default algorithm that keeps the hash of the plugin's versions before 2.x.
pub const LEGACY_DEFAULT: &str = "BLAKE2B_LEGACY_DEFAULT";

/// The node settings masking reads: the salt and the default algorithm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    salt: [u8; 16],
    /// `plugins.security.masked_fields.algorithm.default`: unset is `BLAKE2b`.
    default: Default,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Default {
    Blake2b,
    Legacy,
    Digest(Algorithm),
}

impl std::default::Default for Config {
    fn default() -> Self {
        Self::new(DEFAULT_SALT, None).unwrap_or(Self {
            salt: [0; 16],
            default: Default::Blake2b,
        })
    }
}

impl Config {
    /// The configuration of `salt` (its first 16 bytes) and the default algorithm `default`.
    ///
    /// # Errors
    ///
    /// A salt shorter than 16 bytes, or an algorithm that is neither a known message digest nor
    /// [`LEGACY_DEFAULT`].
    pub fn new(salt: &str, default: Option<&str>) -> Result<Self, String> {
        let bytes = salt.as_bytes();
        if bytes.len() < 16 {
            return Err("the compliance salt must contain at least 16 bytes".to_owned());
        }
        let mut first = [0_u8; 16];
        first.copy_from_slice(&bytes[..16]);
        let default = match default.filter(|name| !name.is_empty()) {
            None => Default::Blake2b,
            Some(name) if name.eq_ignore_ascii_case(LEGACY_DEFAULT) => Default::Legacy,
            Some(name) => Default::Digest(Algorithm::named(name)?),
        };
        Ok(Self {
            salt: first,
            default,
        })
    }
}

/// A message digest, by its Java name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Algorithm {
    Md5,
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
    Sha512_224,
    Sha512_256,
    Sha3_224,
    Sha3_256,
    Sha3_384,
    Sha3_512,
}

impl Algorithm {
    /// The digest Java's `MessageDigest.getInstance` gives for `name`, in any case.
    fn named(name: &str) -> Result<Self, String> {
        let algorithm = match name.to_ascii_uppercase().as_str() {
            "MD5" => Self::Md5,
            "SHA-1" | "SHA1" | "SHA" => Self::Sha1,
            "SHA-224" => Self::Sha224,
            "SHA-256" => Self::Sha256,
            "SHA-384" => Self::Sha384,
            "SHA-512" => Self::Sha512,
            "SHA-512/224" => Self::Sha512_224,
            "SHA-512/256" => Self::Sha512_256,
            "SHA3-224" => Self::Sha3_224,
            "SHA3-256" => Self::Sha3_256,
            "SHA3-384" => Self::Sha3_384,
            "SHA3-512" => Self::Sha3_512,
            _ => return Err(format!("Invalid algorithm {name}")),
        };
        Ok(algorithm)
    }

    fn digest(self, input: &[u8]) -> Vec<u8> {
        match self {
            Self::Md5 => Md5::digest(input).to_vec(),
            Self::Sha1 => Sha1::digest(input).to_vec(),
            Self::Sha224 => Sha224::digest(input).to_vec(),
            Self::Sha256 => Sha256::digest(input).to_vec(),
            Self::Sha384 => Sha384::digest(input).to_vec(),
            Self::Sha512 => Sha512::digest(input).to_vec(),
            Self::Sha512_224 => Sha512_224::digest(input).to_vec(),
            Self::Sha512_256 => Sha512_256::digest(input).to_vec(),
            Self::Sha3_224 => Sha3_224::digest(input).to_vec(),
            Self::Sha3_256 => Sha3_256::digest(input).to_vec(),
            Self::Sha3_384 => Sha3_384::digest(input).to_vec(),
            Self::Sha3_512 => Sha3_512::digest(input).to_vec(),
        }
    }
}

/// One `masked_fields` entry.
#[derive(Debug, Clone)]
pub struct Expression {
    field: Pattern,
    how: How,
}

#[derive(Debug, Clone)]
enum How {
    /// The default algorithm.
    Default,
    Digest(Algorithm),
    /// Each regular expression's matches replaced in turn.
    Replace(Vec<(Regex, String)>),
}

impl Expression {
    /// The entry that masks every field with the default algorithm.
    #[must_use]
    pub fn all() -> Self {
        Self {
            field: Pattern::new("*"),
            how: How::Default,
        }
    }

    /// Parses `source`.
    ///
    /// # Errors
    ///
    /// The plugin's messages: an unknown algorithm, a regular expression not between slashes or that does not
    /// compile, or a regex without its replacement.
    pub fn parse(source: &str) -> Result<Self, String> {
        let tokens: Vec<&str> = source.split("::").collect();
        let field = Pattern::new(tokens[0]);
        let how = match tokens.len() {
            1 => How::Default,
            2 => How::Digest(Algorithm::named(tokens[1])?),
            count if count % 2 == 1 => How::Replace(
                tokens[1..]
                    .chunks(2)
                    .map(|pair| replacement(pair[0], pair[1]))
                    .collect::<Result<_, _>>()?,
            ),
            _ => {
                return Err(
                    "A field masking expression must have the form 'field_name', 'field_name::algorithm', \
                     'field_name::regex::replacement' or 'field_name::(regex::replacement)+'"
                        .to_owned(),
                );
            }
        };
        Ok(Self { field, how })
    }
}

/// A regex and replacement pair: the regex between slashes, the replacement with `$1` for a group.
fn replacement(regex: &str, replacement: &str) -> Result<(Regex, String), String> {
    let body = regex
        .strip_prefix('/')
        .and_then(|rest| rest.strip_suffix('/'))
        .filter(|_| regex.len() >= 2)
        .ok_or_else(|| "A regular expression needs to be wrapped in /.../".to_owned())?;
    let compiled = Regex::new(body).map_err(|err| err.to_string())?;
    Ok((compiled, replacement.to_owned()))
}

/// The masking of one index for one user: the `masked_fields` of each grant that applies. A field is masked as the
/// first entry that names it says, grant by grant.
#[derive(Debug, Clone)]
pub struct Masks {
    grants: Vec<Vec<Expression>>,
    config: Config,
}

impl Masks {
    /// The masks of `grants`, each a grant's parsed entries, with `config`.
    #[must_use]
    pub fn new(grants: Vec<Vec<Expression>>, config: Config) -> Self {
        Self { grants, config }
    }

    /// The entry that masks the field at the dotted `path`, if any.
    fn expression(&self, path: &str) -> Option<&Expression> {
        let path = path.strip_suffix(".keyword").unwrap_or(path);
        self.grants
            .iter()
            .flatten()
            .find(|expression| expression.field.matches(path))
    }

    /// Whether the field at the dotted `path` is masked.
    #[must_use]
    pub fn masks(&self, path: &str) -> bool {
        self.expression(path).is_some()
    }

    /// Whether the field at the dotted `path` or one inside it may be masked.
    #[must_use]
    pub fn masks_in(&self, path: &str) -> bool {
        let mut entries = self.grants.iter().flatten();
        entries.any(|entry| entry.field.may_match_in(path))
    }

    /// The string `value` of the field at `path` as the user sees it: masked, or `None` when the field is not.
    #[must_use]
    pub fn mask(&self, path: &str, value: &str) -> Option<String> {
        let expression = self.expression(path)?;
        Some(match &expression.how {
            How::Replace(pairs) => pairs.iter().fold(value.to_owned(), |text, (regex, with)| {
                regex.replace_all(&text, with.as_str()).into_owned()
            }),
            How::Digest(algorithm) => hex(&algorithm.digest(value.as_bytes())),
            How::Default => match self.config.default {
                Default::Blake2b => hex(&blake2b::hash256(
                    value.as_bytes(),
                    &self.config.salt,
                    &[0; 16],
                )),
                Default::Legacy => hex(&blake2b::hash256(
                    value.as_bytes(),
                    &[0; 16],
                    &self.config.salt,
                )),
                Default::Digest(algorithm) => hex(&algorithm.digest(value.as_bytes())),
            },
        })
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0xF)]));
    }
    out
}

#[cfg(test)]
mod tests;
