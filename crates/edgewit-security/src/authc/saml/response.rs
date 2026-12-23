//! What an identity provider answers about a user (SAML Core §3.2.2, SAML Profiles §4.1.4): which answers count, and who
//! they are about. Only what the provider signed is read.

use roxmltree::Node;

use super::{
    time,
    xml::{self, Refusal, only},
};
use crate::jwt::Key;

const PROTOCOL: &str = "urn:oasis:names:tc:SAML:2.0:protocol";
const ASSERTION: &str = "urn:oasis:names:tc:SAML:2.0:assertion";
const SUCCESS: &str = "urn:oasis:names:tc:SAML:2.0:status:Success";
const BEARER: &str = "urn:oasis:names:tc:SAML:2.0:cm:bearer";

/// How many seconds the clocks of the provider and this node may differ, as with the plugin.
const SKEW: i64 = 180;

/// What an answer must say to count.
pub struct Wanted<'a> {
    /// The provider, and the service that it answers.
    pub issuer: &'a str,
    pub audience: &'a str,
    /// The address that the browser brought the answer to.
    pub address: &'a str,
    /// The request that it answers; none when the user started at the provider.
    pub request: Option<&'a str>,
    /// Seconds since 1970.
    pub now: i64,
}

/// Who signed in.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub name: String,
    /// The kind of name.
    pub format: Option<String>,
    /// The session at the provider, and when it ends.
    pub session: Option<String>,
    pub ends: Option<i64>,
    pub attributes: Vec<(String, Vec<String>)>,
}

impl Identity {
    /// The user in the answer `text`, signed with one of `keys`.
    ///
    /// # Errors
    ///
    /// Why the answer does not count.
    pub fn read(text: &str, keys: &[Key], wanted: &Wanted<'_>) -> Result<Self, Refusal> {
        let document = xml::read(text)?;
        let root = document.root_element();
        if !root.has_tag_name((PROTOCOL, "Response")) || root.attribute("Version") != Some("2.0") {
            return Err(refused("it is no SAML 2.0 Response"));
        }
        let named = |name| document.descendants().filter(move |n| is_named(*n, name));
        if named("EncryptedAssertion").next().is_some() {
            return Err(refused(
                "its assertion is encrypted: turn encryption off at the provider",
            ));
        }
        // One assertion anywhere in the document, so that nothing but the signed one can be read.
        let assertion = only(root, (ASSERTION, "Assertion"))?;
        if named("Assertion").count() != 1 {
            return Err(refused("it has several assertions"));
        }
        let signed = [
            xml::is_signed(root, keys)?,
            xml::is_signed(assertion, keys)?,
        ];
        let count = signed.iter().filter(|is_signed| **is_signed).count();
        if count == 0 {
            return Err(refused("it is not signed"));
        }
        if count != xml::signatures(&document) {
            return Err(refused("it has a signature in an unknown place"));
        }

        let status = only(only(root, (PROTOCOL, "Status"))?, (PROTOCOL, "StatusCode"))?;
        if let Some(status) = status
            .attribute("Value")
            .filter(|status| *status != SUCCESS)
        {
            return Err(Refusal::Why(format!("the provider says [{status}]")));
        }
        if root.attribute("InResponseTo") != wanted.request {
            return Err(refused("it answers another request"));
        }
        let destination = root.attribute("Destination");
        if destination.is_some_and(|own| own != wanted.address) {
            return Err(refused("its Destination is another address"));
        }
        let issuer = xml::children(root, (ASSERTION, "Issuer")).next();
        let own = xml::text(only(assertion, (ASSERTION, "Issuer"))?);
        if own != wanted.issuer || issuer.is_some_and(|issuer| xml::text(issuer) != own) {
            return Err(refused("its Issuer is not idp.entity_id"));
        }
        meets(assertion, wanted)?;
        Ok(Self::of(assertion, wanted.now)?)
    }

    /// The user of `assertion`, all of whose conditions hold.
    fn of(assertion: Node<'_, '_>, now: i64) -> Result<Self, String> {
        let name = only(
            only(assertion, (ASSERTION, "Subject"))?,
            (ASSERTION, "NameID"),
        )?;
        let mut user = Self {
            name: xml::text(name),
            format: name.attribute("Format").map(str::to_owned),
            ..Self::default()
        };
        if user.name.trim().is_empty() {
            return Err("its NameID is empty".to_owned());
        }
        if let Some(login) = xml::children(assertion, (ASSERTION, "AuthnStatement")).next() {
            user.session = login.attribute("SessionIndex").map(str::to_owned);
            user.ends = moment(login, "SessionNotOnOrAfter")?;
            if user.ends.is_some_and(|ends| ends + SKEW <= now) {
                return Err("the session at the provider has ended".to_owned());
            }
        }
        for list in xml::children(assertion, (ASSERTION, "AttributeStatement")) {
            for attribute in xml::children(list, (ASSERTION, "Attribute")) {
                let name = attribute.attribute("Name").unwrap_or_default();
                if user.attributes.iter().any(|(known, _)| known == name) {
                    return Err(format!("it has the attribute [{name}] twice"));
                }
                let values = xml::children(attribute, (ASSERTION, "AttributeValue"));
                let values = values.map(xml::text).collect();
                user.attributes.push((name.to_owned(), values));
            }
        }
        Ok(user)
    }

    /// The values of the attribute `name`.
    #[must_use]
    pub fn values(&self, name: &str) -> &[String] {
        let mut all = self.attributes.iter();
        all.find(|(known, _)| known == name)
            .map_or(&[], |(_, values)| values)
    }
}

fn refused(why: &str) -> Refusal {
    Refusal::Why(why.to_owned())
}

/// Whether `node` is called `name`, in any namespace.
fn is_named(node: Node<'_, '_>, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name
}

/// The time in the attribute `name`.
fn moment(node: Node<'_, '_>, name: &str) -> Result<Option<i64>, String> {
    let text = node.attribute(name);
    text.map(|text| time::read(text).ok_or_else(|| format!("its {name} is no time")))
        .transpose()
}

/// Whether `now` is in the time that `node` gives.
fn is_now(node: Node<'_, '_>, now: i64) -> Result<bool, String> {
    let has_begun = moment(node, "NotBefore")?.is_none_or(|start| start <= now + SKEW);
    let is_over = moment(node, "NotOnOrAfter")?.is_some_and(|end| end + SKEW <= now);
    Ok(has_begun && !is_over)
}

/// Checks that `assertion` was made for this service, this request and this time.
fn meets(assertion: Node<'_, '_>, wanted: &Wanted<'_>) -> Result<(), String> {
    let conditions = only(assertion, (ASSERTION, "Conditions"))?;
    if !is_now(conditions, wanted.now)? {
        return Err("it is too old, or not valid yet".to_owned());
    }
    // Each restriction must hold (SAML Core §2.5.1.4), and there must be one: without it, the answer to another service
    // would count here.
    let mut restrictions = xml::children(conditions, (ASSERTION, "AudienceRestriction")).peekable();
    let is_for_us = restrictions.peek().is_some()
        && restrictions.all(|restriction| {
            let mut all = xml::children(restriction, (ASSERTION, "Audience"));
            all.any(|audience| xml::text(audience) == wanted.audience)
        });
    if !is_for_us {
        return Err("its Audience is not sp.entity_id".to_owned());
    }
    let subject = only(assertion, (ASSERTION, "Subject"))?;
    for confirmation in xml::children(subject, (ASSERTION, "SubjectConfirmation")) {
        let mut data = xml::children(confirmation, (ASSERTION, "SubjectConfirmationData"));
        let Some(data) = data.next() else {
            continue;
        };
        let request = data.attribute("InResponseTo");
        if confirmation.attribute("Method") == Some(BEARER)
            && data.attribute("Recipient") == Some(wanted.address)
            && (request.is_none() || request == wanted.request)
            && data.has_attribute("NotOnOrAfter")
            && is_now(data, wanted.now)?
        {
            return Ok(());
        }
    }
    Err("no SubjectConfirmation is for this address, request and time".to_owned())
}

#[cfg(test)]
mod tests;
