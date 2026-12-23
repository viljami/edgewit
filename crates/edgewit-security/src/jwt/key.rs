//! A key that checks JWT signatures: a shared secret, or an RSA or elliptic curve public key from a PEM file or a JSON
//! Web Key (RFC 7517, RFC 7518).

use std::fmt;

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use ring::{digest, hmac, signature};
use serde_json::{Map, Value};

use crate::der::{BIT_STRING, CONTEXT_0, INTEGER, OBJECT_ID, Reader, SEQUENCE};

/// The object ids of the keys, in DER: rsaEncryption, prime256v1 and secp384r1.
const RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const P384: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x22];

#[derive(Clone, PartialEq, Eq)]
enum Material {
    Secret(Vec<u8>),
    Rsa {
        modulus: Vec<u8>,
        exponent: Vec<u8>,
    },
    /// Uncompressed points.
    P256(Vec<u8>),
    P384(Vec<u8>),
}

/// A key, with the id and the algorithm its JSON Web Key gives it.
#[derive(Clone, PartialEq, Eq)]
pub struct Key {
    material: Material,
    pub id: Option<String>,
    algorithm: Option<String>,
}

/// Never the key: it may be a secret.
impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.material {
            Material::Secret(_) => "secret",
            Material::Rsa { .. } => "RSA",
            Material::P256(_) => "P-256",
            Material::P384(_) => "P-384",
        };
        write!(f, "Key({kind}, {:?})", self.id)
    }
}

impl Key {
    /// The key of a `signing_key` setting, as OpenSearch reads it: a public key in PEM, with or without its
    /// `BEGIN PUBLIC KEY` lines, or a secret in base64.
    ///
    /// # Errors
    ///
    /// Why it cannot be used. Never the key itself.
    pub fn from_setting(text: &str) -> Result<Self, String> {
        let is_pem = text.contains("-----BEGIN");
        let encoded: String = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("-----"))
            .flat_map(str::split_whitespace)
            .collect();
        let bytes = STANDARD
            .decode(&encoded)
            .or_else(|_| URL_SAFE_NO_PAD.decode(encoded.trim_end_matches('=')))
            .map_err(|_| "is neither a PEM public key nor base64".to_owned())?;
        let material = match public_key(&bytes) {
            Some(material) => material,
            None if is_pem || is_public(&bytes) => {
                return Err(
                    "is a key or certificate that cannot be used, and a public one is no secret: give a public key \
                     (BEGIN PUBLIC KEY) of RSA, P-256 or P-384, or a secret in base64"
                        .to_owned(),
                );
            }
            None if bytes.len() < 32 => {
                return Err("is a secret of less than 32 bytes, too short for HS256".to_owned());
            }
            None => Material::Secret(bytes),
        };
        Ok(Self {
            material,
            id: None,
            algorithm: None,
        })
    }

    /// The public key of the X.509 certificate `der`; `None` for one that signs nothing this module checks. The certificate
    /// itself is not checked: who names it here trusts it.
    #[must_use]
    pub fn from_certificate(der: &[u8]) -> Option<Self> {
        // RFC 5280 §4.1: the version, which only version 1 leaves out, then the serial number, the signature algorithm,
        // the issuer, the validity and the subject come before the key.
        let mut certificate = Reader(Reader(der).value(SEQUENCE)?);
        let mut content = Reader(certificate.value(SEQUENCE)?);
        let _version = content.value(CONTEXT_0);
        content.value(INTEGER)?;
        for _ in 0..4 {
            content.value(SEQUENCE)?;
        }
        Some(Self {
            material: public_key(content.0)?,
            id: None,
            algorithm: None,
        })
    }

    /// The secret that the text `secret` stands for, long enough for HS512.
    #[must_use]
    pub fn from_secret(secret: &str) -> Self {
        let sum = digest::digest(&digest::SHA512, secret.as_bytes());
        Self {
            material: Material::Secret(sum.as_ref().to_vec()),
            id: None,
            algorithm: None,
        }
    }

    /// The JSON Web Token with these `claims`, signed with this secret; `None` for a public key, which signs nothing.
    #[must_use]
    pub fn token(&self, claims: &Map<String, Value>) -> Option<String> {
        let Material::Secret(secret) = &self.material else {
            return None;
        };
        let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"HS512"}"#);
        let claims = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).ok()?);
        let signed = format!("{header}.{claims}");
        let key = hmac::Key::new(hmac::HMAC_SHA512, secret);
        let signature = URL_SAFE_NO_PAD.encode(hmac::sign(&key, signed.as_bytes()));
        Some(format!("{signed}.{signature}"))
    }

    /// The key of the JSON Web Key `jwk`; `None` for one that signs nothing this module checks.
    #[must_use]
    pub fn from_jwk(jwk: &Value) -> Option<Self> {
        let text = |name: &str| jwk.get(name).and_then(Value::as_str);
        let bytes = |name: &str| {
            URL_SAFE_NO_PAD
                .decode(text(name)?.trim_end_matches('='))
                .ok()
        };
        if text("use").is_some_and(|usage| usage != "sig") {
            return None;
        }
        let point = |size: usize| {
            let (x, y) = (bytes("x")?, bytes("y")?);
            (x.len() == size && y.len() == size).then(|| [&[4][..], &x, &y].concat())
        };
        let material = match (text("kty")?, text("crv")) {
            ("RSA", _) => {
                let stripped = |name| {
                    let bytes = bytes(name)?;
                    let zeros = bytes.iter().take_while(|byte| **byte == 0).count();
                    Some(bytes[zeros..].to_vec())
                };
                Material::Rsa {
                    modulus: stripped("n")?,
                    exponent: stripped("e")?,
                }
            }
            ("EC", Some("P-256")) => Material::P256(point(32)?),
            ("EC", Some("P-384")) => Material::P384(point(48)?),
            _ => return None,
        };
        Some(Self {
            material,
            id: text("kid").map(str::to_owned),
            algorithm: text("alg").map(str::to_owned),
        })
    }

    /// Whether `signature` is this key's signature of `message` with the JWT algorithm `algorithm`. A key checks only the
    /// algorithms of its own kind, so a public key is never taken for a secret.
    #[must_use]
    pub fn verifies(&self, algorithm: &str, message: &[u8], signature: &[u8]) -> bool {
        if self
            .algorithm
            .as_deref()
            .is_some_and(|own| own != algorithm)
        {
            return false;
        }
        match &self.material {
            Material::Secret(secret) => {
                let (kind, least) = match algorithm {
                    "HS256" => (hmac::HMAC_SHA256, 32),
                    "HS384" => (hmac::HMAC_SHA384, 48),
                    "HS512" => (hmac::HMAC_SHA512, 64),
                    _ => return false,
                };
                // RFC 7518 §3.2: a secret is at least as long as the hash.
                secret.len() >= least
                    && hmac::verify(&hmac::Key::new(kind, secret), message, signature).is_ok()
            }
            Material::Rsa { modulus, exponent } => {
                let kind = match algorithm {
                    "RS256" => &signature::RSA_PKCS1_2048_8192_SHA256,
                    "RS384" => &signature::RSA_PKCS1_2048_8192_SHA384,
                    "RS512" => &signature::RSA_PKCS1_2048_8192_SHA512,
                    "PS256" => &signature::RSA_PSS_2048_8192_SHA256,
                    "PS384" => &signature::RSA_PSS_2048_8192_SHA384,
                    "PS512" => &signature::RSA_PSS_2048_8192_SHA512,
                    _ => return false,
                };
                let key = signature::RsaPublicKeyComponents {
                    n: modulus,
                    e: exponent,
                };
                key.verify(kind, message, signature).is_ok()
            }
            Material::P256(point) if algorithm == "ES256" => {
                let kind = &signature::ECDSA_P256_SHA256_FIXED;
                let key = signature::UnparsedPublicKey::new(kind, point);
                key.verify(message, signature).is_ok()
            }
            Material::P384(point) if algorithm == "ES384" => {
                let kind = &signature::ECDSA_P384_SHA384_FIXED;
                let key = signature::UnparsedPublicKey::new(kind, point);
                key.verify(message, signature).is_ok()
            }
            Material::P256(_) | Material::P384(_) => false,
        }
    }
}

/// Whether `bytes` are a key or certificate in DER or PEM, whatever its kind. Taken for a secret, it would let everyone
/// who has it sign tokens.
fn is_public(bytes: &[u8]) -> bool {
    let mut der = Reader(bytes);
    let is_der = der.value(SEQUENCE).is_some() && der.0.is_empty();
    is_der || bytes.starts_with(b"-----BEGIN")
}

/// The key of a `SubjectPublicKeyInfo` (RFC 5280 §4.1).
fn public_key(der: &[u8]) -> Option<Material> {
    let mut info = Reader(Reader(der).value(SEQUENCE)?);
    let mut algorithm = Reader(info.value(SEQUENCE)?);
    let kind = algorithm.value(OBJECT_ID)?;
    // The first byte of a bit string says how many bits of the last are unused: none in a key.
    let key = info.value(BIT_STRING)?.strip_prefix(&[0])?;
    if kind == RSA {
        let mut parts = Reader(Reader(key).value(SEQUENCE)?);
        return Some(Material::Rsa {
            modulus: parts.unsigned()?.to_vec(),
            exponent: parts.unsigned()?.to_vec(),
        });
    }
    match algorithm.value(OBJECT_ID)? {
        P256 => Some(Material::P256(key.to_vec())),
        P384 => Some(Material::P384(key.to_vec())),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
