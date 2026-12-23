//! What a browser takes to the identity provider in the address it is sent to (SAML Bindings §3.4): the wish to sign in,
//! and the wish to sign out.

use std::{
    fmt::{self, Write as _},
    sync::Arc,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ring::{rand::SystemRandom, rsa, signature};

use super::xml::escape;

/// Signs requests with the key in `sp.signature_private_key`.
#[derive(Clone)]
pub struct Signer {
    key: Arc<rsa::KeyPair>,
    algorithm: &'static str,
    padding: &'static dyn signature::RsaEncoding,
}

/// Never the key.
impl fmt::Debug for Signer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Signer({})", self.algorithm)
    }
}

impl Signer {
    /// The signer with the RSA key `pem` (`BEGIN PRIVATE KEY`), and the algorithm called `algorithm`.
    ///
    /// # Errors
    ///
    /// Why it cannot be used. Never the key itself.
    pub fn new(pem: &str, algorithm: Option<&str>) -> Result<Self, String> {
        let name = algorithm.unwrap_or("RSA_SHA256");
        let kind = name.rsplit('#').next().unwrap_or_default();
        let (algorithm, padding): (_, &'static dyn signature::RsaEncoding) =
            match kind.to_ascii_lowercase().replace('_', "-").as_str() {
                "rsa-sha256" => (
                    "http://www.w3.org/2001/04/xmldsig-more#rsa-sha256",
                    &signature::RSA_PKCS1_SHA256,
                ),
                "rsa-sha384" => (
                    "http://www.w3.org/2001/04/xmldsig-more#rsa-sha384",
                    &signature::RSA_PKCS1_SHA384,
                ),
                "rsa-sha512" => (
                    "http://www.w3.org/2001/04/xmldsig-more#rsa-sha512",
                    &signature::RSA_PKCS1_SHA512,
                ),
                _ => return Err(format!("sp.signature_algorithm [{name}] is not supported")),
            };
        let lines = pem.lines().filter(|line| !line.contains("-----"));
        let encoded: String = lines.flat_map(str::split_whitespace).collect();
        let key = STANDARD
            .decode(encoded)
            .ok()
            .and_then(|der| rsa::KeyPair::from_pkcs8(&der).ok())
            .ok_or("sp.signature_private_key is no RSA key in PKCS #8 (BEGIN PRIVATE KEY)")?;
        Ok(Self {
            key: Arc::new(key),
            algorithm,
            padding,
        })
    }

    fn sign(&self, message: &str) -> Option<Vec<u8>> {
        let mut made = vec![0; self.key.public().modulus_len()];
        let (random, message) = (SystemRandom::new(), message.as_bytes());
        let done = self.key.sign(self.padding, &random, message, &mut made);
        done.ok().map(|()| made)
    }
}

/// A request that a browser takes to the provider.
pub struct Request<'a> {
    pub id: &'a str,
    /// When it is made, as SAML writes it.
    pub at: &'a str,
    /// Where it goes.
    pub to: &'a str,
    /// `sp.entity_id`.
    pub from: &'a str,
}

impl Request<'_> {
    /// Asks for the user to sign in and to be sent back to `address`; with `again`, even one who already is.
    #[must_use]
    pub fn sign_in(&self, address: &str, again: bool) -> String {
        let more = format!(
            r#"{} ProtocolBinding="urn:oasis:names:tc:SAML:2.0:bindings:HTTP-POST" AssertionConsumerServiceURL="{}""#,
            if again { r#" ForceAuthn="true""# } else { "" },
            escaped(address)
        );
        let content = r#"<samlp:NameIDPolicy Format="urn:oasis:names:tc:SAML:1.1:nameid-format:unspecified" AllowCreate="true"/>"#;
        self.message("AuthnRequest", &more, content)
    }

    /// Asks for the user `name` to be signed out of `session`.
    #[must_use]
    pub fn sign_out(&self, name: &str, session: Option<&str>) -> String {
        let mut content = format!("<saml:NameID>{}</saml:NameID>", escaped(name));
        if let Some(session) = session {
            let session = escaped(session);
            let _ = write!(
                content,
                "<samlp:SessionIndex>{session}</samlp:SessionIndex>"
            );
        }
        self.message("LogoutRequest", "", &content)
    }

    fn message(&self, name: &str, more: &str, content: &str) -> String {
        let [id, at, to, from] = [self.id, self.at, self.to, self.from].map(escaped);
        format!(
            r#"<samlp:{name} xmlns:samlp="urn:oasis:names:tc:SAML:2.0:protocol" xmlns:saml="urn:oasis:names:tc:SAML:2.0:assertion" ID="{id}" Version="2.0" IssueInstant="{at}" Destination="{to}"{more}><saml:Issuer>{from}</saml:Issuer>{content}</samlp:{name}>"#
        )
    }

    /// The address that takes `message` to the provider, signed by `signer` if there is one.
    #[must_use]
    pub fn address(&self, message: &str, signer: Option<&Signer>) -> String {
        let mut query = format!(
            "SAMLRequest={}",
            percent(&STANDARD.encode(deflated(message.as_bytes())))
        );
        if let Some(signer) = signer {
            query = format!("{query}&SigAlg={}", percent(signer.algorithm));
            let signature = signer.sign(&query).unwrap_or_default();
            query = format!("{query}&Signature={}", percent(&STANDARD.encode(signature)));
        }
        let between = if self.to.contains('?') { '&' } else { '?' };
        format!("{}{between}{query}", self.to)
    }
}

/// `value` as text in an element or an attribute.
fn escaped(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    escape(value, &mut out);
    out
}

/// `bytes` in the format DEFLATE (RFC 1951), which SAML asks for, in stored blocks: a request is too short for
/// compression to matter.
fn deflated(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 5);
    let mut blocks = bytes.chunks(usize::from(u16::MAX)).peekable();
    while let Some(block) = blocks.next() {
        let length = u16::try_from(block.len()).unwrap_or(u16::MAX);
        out.push(u8::from(blocks.peek().is_none()));
        out.extend(length.to_le_bytes());
        out.extend((!length).to_le_bytes());
        out.extend(block);
    }
    out
}

/// `text` inside a URL query.
fn percent(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests;
