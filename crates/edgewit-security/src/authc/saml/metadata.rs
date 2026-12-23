//! What an identity provider publishes about itself (SAML Metadata §2.4): where its users sign in and out, and the
//! certificates of the keys it signs with.

use roxmltree::Node;

use super::xml;
use crate::jwt::Key;

pub const NAMESPACE: &str = "urn:oasis:names:tc:SAML:2.0:metadata";
const SIGNATURES: &str = "http://www.w3.org/2000/09/xmldsig#";
const REDIRECT: &str = "urn:oasis:names:tc:SAML:2.0:bindings:HTTP-Redirect";

/// An identity provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Idp {
    pub entity_id: String,
    /// Where a browser is sent to sign in, and to sign out.
    pub sign_in: String,
    pub sign_out: Option<String>,
    pub keys: Vec<Key>,
}

impl Idp {
    /// The provider `entity_id` in the metadata `text`.
    ///
    /// # Errors
    ///
    /// Why it cannot be used.
    pub fn read(text: &str, entity_id: &str) -> Result<Self, String> {
        let document = xml::read(text)?;
        let entity = document
            .descendants()
            .filter(|node| node.has_tag_name((NAMESPACE, "EntityDescriptor")))
            .find(|node| node.attribute("entityID") == Some(entity_id))
            .ok_or_else(|| format!("it does not describe idp.entity_id [{entity_id}]"))?;
        let idp = xml::only(entity, (NAMESPACE, "IDPSSODescriptor"))?;
        let keys: Vec<Key> = xml::children(idp, (NAMESPACE, "KeyDescriptor"))
            .filter(|key| key.attribute("use").is_none_or(|usage| usage == "signing"))
            .flat_map(|key| key.descendants())
            .filter(|node| node.has_tag_name((SIGNATURES, "X509Certificate")))
            .filter_map(|certificate| Key::from_certificate(&xml::bytes(certificate)?))
            .collect();
        if keys.is_empty() {
            return Err("it has no signing certificate with an RSA, P-256 or P-384 key".to_owned());
        }
        Ok(Self {
            entity_id: entity_id.to_owned(),
            sign_in: address(idp, "SingleSignOnService")?
                .ok_or("it has no SingleSignOnService with the binding HTTP-Redirect")?,
            sign_out: address(idp, "SingleLogoutService")?,
            keys,
        })
    }
}

/// The address of the service `name` that takes a browser's request.
fn address(idp: Node<'_, '_>, name: &'static str) -> Result<Option<String>, String> {
    let mut services = xml::children(idp, (NAMESPACE, name));
    let service = services.find(|service| service.attribute("Binding") == Some(REDIRECT));
    let Some(address) = service.and_then(|service| service.attribute("Location")) else {
        return Ok(None);
    };
    let is_web = address.starts_with("https://") || address.starts_with("http://");
    // It goes into a header, between quotes.
    if !is_web || !address.bytes().all(|b| b.is_ascii_graphic() && b != b'"') {
        return Err(format!("the Location of {name} is no web address"));
    }
    Ok(Some(address.to_owned()))
}

#[cfg(test)]
mod tests;
