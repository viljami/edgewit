//! XML signatures (<https://www.w3.org/TR/xmldsig-core1/>) as SAML uses them: an element that holds its own signature,
//! checked over its canonical form (<https://www.w3.org/TR/xml-exc-c14n/>). All else a signature could say is refused:
//! other references, other transforms, SHA-1.

use std::collections::{BTreeMap, BTreeSet};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ring::digest;
use roxmltree::{Document, Node, NodeId, ParsingOptions};

use crate::jwt::Key;

const SIGNATURES: &str = "http://www.w3.org/2000/09/xmldsig#";
const EXCLUSIVE: &str = "http://www.w3.org/2001/10/xml-exc-c14n#";
const INCLUSIVE: &str = "http://www.w3.org/TR/2001/REC-xml-c14n-20010315";
const ENVELOPED: &str = "http://www.w3.org/2000/09/xmldsig#enveloped-signature";
const XML: &str = "http://www.w3.org/XML/1998/namespace";

/// The most nodes in a document. A response of a user in a thousand groups has a few thousand.
const LARGEST: u32 = 50_000;

/// The most elements inside each other, and the most namespaces. SAML needs about 10 of both. Anyone may send a document,
/// and the time and the stack that its canonical form takes grow with them, before any signature can be checked.
const DEEPEST: usize = 50;
const NAMESPACES: usize = 50;

/// The document `text`, whose `ID`s are unique. No DTD is read, and no processing instruction is taken.
///
/// # Errors
///
/// Why it is not taken.
pub fn read(text: &str) -> Result<Document<'_>, String> {
    if namespaces(text) > NAMESPACES {
        return Err(format!("it has more than {NAMESPACES} namespaces"));
    }
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: LARGEST,
        ..ParsingOptions::default()
    };
    let document = Document::parse_with_options(text, options)
        .map_err(|err| format!("it is not readable XML: {err}"))?;
    if document.descendants().any(|node| node.is_pi()) {
        return Err("it has a processing instruction".to_owned());
    }
    if document
        .descendants()
        .any(|node| node.ancestors().nth(DEEPEST + 1).is_some())
    {
        return Err(format!(
            "more than {DEEPEST} of its elements are inside each other"
        ));
    }
    let mut ids = BTreeSet::new();
    let all = document.descendants();
    if all
        .filter_map(|node| node.attribute("ID"))
        .any(|id| !ids.insert(id))
    {
        return Err("two of its elements have the same ID".to_owned());
    }
    Ok(document)
}

/// How many different declarations of namespaces `text` has: at least as many as a reader finds.
fn namespaces(text: &str) -> usize {
    let declared = text.split("xmlns").skip(1).filter_map(|rest| {
        let at = rest.find(['"', '\''])?;
        let (prefix, value) = rest.split_at(at);
        let quote = value.chars().next()?;
        Some((prefix, value[1..].split(quote).next()))
    });
    declared.collect::<BTreeSet<_>>().len()
}

/// The elements in `parent` with this name.
pub fn children<'a, 'i>(
    parent: Node<'a, 'i>,
    (namespace, name): (&'static str, &'static str),
) -> impl Iterator<Item = Node<'a, 'i>> {
    parent
        .children()
        .filter(move |node| node.has_tag_name((namespace, name)))
}

/// The only element in `parent` with this name.
///
/// # Errors
///
/// It has none, or several.
pub fn only<'a, 'i>(
    parent: Node<'a, 'i>,
    name: (&'static str, &'static str),
) -> Result<Node<'a, 'i>, String> {
    let mut found = children(parent, name);
    match (found.next(), found.next()) {
        (Some(only), None) => Ok(only),
        (None, _) => Err(format!("{} is missing", name.1)),
        _ => Err(format!("there are several {}", name.1)),
    }
}

/// The text in `node`. A comment inside does not end it.
pub fn text(node: Node<'_, '_>) -> String {
    let texts = node.children().filter(Node::is_text);
    texts.filter_map(|text| text.text()).collect()
}

/// The bytes that `node` holds in base64, on any number of lines.
pub fn bytes(node: Node<'_, '_>) -> Option<Vec<u8>> {
    let text: String = text(node).split_whitespace().collect();
    STANDARD.decode(text).ok()
}

/// Why a signature does not count.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// None of the known keys made it: the provider may have a new one.
    Key,
    Why(String),
}

impl From<String> for Refusal {
    fn from(why: String) -> Self {
        Self::Why(why)
    }
}

/// Whether `element` holds a signature of itself, which one of `keys` made.
///
/// # Errors
///
/// It holds one that does not count.
pub fn is_signed(element: Node<'_, '_>, keys: &[Key]) -> Result<bool, Refusal> {
    if children(element, (SIGNATURES, "Signature"))
        .next()
        .is_none()
    {
        return Ok(false);
    }
    let own = |parent, name| only(parent, (SIGNATURES, name));
    let signature = own(element, "Signature")?;
    let info = own(signature, "SignedInfo")?;
    let reference = own(info, "Reference")?;
    let id = element.attribute("ID").unwrap_or_default();
    if id.is_empty() || reference.attribute("URI") != Some(format!("#{id}").as_str()) {
        return Err(Refusal::Why("a signature is of something else".to_owned()));
    }

    let mut form = Form::Inclusive;
    for transform in own(reference, "Transforms")?
        .children()
        .filter(Node::is_element)
    {
        if algorithm(transform) != ENVELOPED {
            form = Form::of(transform)?;
        }
    }
    let kind = match algorithm(own(reference, "DigestMethod")?) {
        "http://www.w3.org/2001/04/xmlenc#sha256" => &digest::SHA256,
        "http://www.w3.org/2001/04/xmldsig-more#sha384" => &digest::SHA384,
        "http://www.w3.org/2001/04/xmlenc#sha512" => &digest::SHA512,
        other => return Err(unsupported(other)),
    };
    let content = form.write(element, Some(signature.id()));
    let sum = digest::digest(kind, content.as_bytes());
    if bytes(own(reference, "DigestValue")?).as_deref() != Some(sum.as_ref()) {
        return Err(Refusal::Why(
            "it was changed after it was signed".to_owned(),
        ));
    }

    let method = match algorithm(own(info, "SignatureMethod")?) {
        "http://www.w3.org/2001/04/xmldsig-more#rsa-sha256" => "RS256",
        "http://www.w3.org/2001/04/xmldsig-more#rsa-sha384" => "RS384",
        "http://www.w3.org/2001/04/xmldsig-more#rsa-sha512" => "RS512",
        "http://www.w3.org/2001/04/xmldsig-more#ecdsa-sha256" => "ES256",
        "http://www.w3.org/2001/04/xmldsig-more#ecdsa-sha384" => "ES384",
        other => return Err(unsupported(other)),
    };
    let signed = Form::of(own(info, "CanonicalizationMethod")?)?.write(info, None);
    let value = bytes(own(signature, "SignatureValue")?).unwrap_or_default();
    if keys
        .iter()
        .any(|key| key.verifies(method, signed.as_bytes(), &value))
    {
        Ok(true)
    } else {
        Err(Refusal::Key)
    }
}

/// How many signatures `document` has, wherever they are.
pub fn signatures(document: &Document<'_>) -> usize {
    let all = document.descendants();
    all.filter(|node| node.has_tag_name((SIGNATURES, "Signature")))
        .count()
}

fn algorithm<'a>(node: Node<'a, '_>) -> &'a str {
    node.attribute("Algorithm").unwrap_or_default()
}

fn unsupported(algorithm: &str) -> Refusal {
    Refusal::Why(format!("a signature uses [{algorithm}]"))
}

/// The way XML is written before it is signed. Comments are left out.
#[derive(Debug, PartialEq, Eq)]
enum Form {
    /// Each element declares all namespaces it is in.
    Inclusive,
    /// Each element declares the namespaces it uses, and those of these prefixes.
    Exclusive(Vec<String>),
}

impl Form {
    fn of(method: Node<'_, '_>) -> Result<Self, Refusal> {
        match algorithm(method) {
            INCLUSIVE => Ok(Self::Inclusive),
            EXCLUSIVE => {
                let list = children(method, (EXCLUSIVE, "InclusiveNamespaces")).next();
                let list = list.and_then(|list| list.attribute("PrefixList"));
                let prefixes = list.unwrap_or_default().split_whitespace();
                Ok(Self::Exclusive(
                    prefixes
                        .map(|prefix| if prefix == "#default" { "" } else { prefix })
                        .map(str::to_owned)
                        .collect(),
                ))
            }
            other => Err(unsupported(other)),
        }
    }

    /// `element` in this form, without the element `skipped`.
    fn write(&self, element: Node<'_, '_>, skipped: Option<NodeId>) -> String {
        let mut out = String::new();
        self.element(element, skipped, &BTreeMap::new(), &mut out);
        out
    }

    /// Writes `element` to `out`, in which the namespaces `declared` hold, by prefix.
    fn element<'a>(
        &self,
        element: Node<'a, '_>,
        skipped: Option<NodeId>,
        declared: &BTreeMap<&'a str, &'a str>,
        out: &mut String,
    ) {
        let source = element.document().input_text();
        let name = &source[element.range().start + 1..];
        let end = name.find(|end: char| end.is_whitespace() || matches!(end, '/' | '>'));
        let name = &name[..end.unwrap_or(name.len())];
        let mut attributes: Vec<_> = element
            .attributes()
            .map(|own| {
                let place = (own.namespace().unwrap_or_default(), own.name());
                (place, &source[own.range_qname()], own.value())
            })
            .collect();
        attributes.sort_unstable();

        let mut prefixes = BTreeSet::from([prefix(name)]);
        match self {
            Self::Inclusive => {
                prefixes.insert("");
                let all = element.namespaces();
                prefixes.extend(all.map(|own| own.name().unwrap_or_default()));
            }
            Self::Exclusive(more) => {
                let named = attributes.iter().map(|(_, name, _)| prefix(name));
                prefixes.extend(named.filter(|prefix| !prefix.is_empty()));
                prefixes.extend(more.iter().filter_map(|prefix| {
                    let mut all = element.namespaces();
                    all.find(|own| own.name().unwrap_or_default() == prefix)
                        .map(|own| own.name().unwrap_or_default())
                }));
            }
        }

        out.push('<');
        out.push_str(name);
        let mut declared = declared.clone();
        for prefix in prefixes {
            let asked = Some(prefix).filter(|prefix| !prefix.is_empty());
            let uri = element.lookup_namespace_uri(asked).unwrap_or_default();
            if uri == XML || declared.get(prefix).copied().unwrap_or_default() == uri {
                continue;
            }
            declared.insert(prefix, uri);
            let colon = if prefix.is_empty() { "" } else { ":" };
            write_attribute(&format!("xmlns{colon}{prefix}"), uri, out);
        }
        for (_, name, value) in attributes {
            write_attribute(name, value, out);
        }
        out.push('>');
        for child in element.children().filter(|own| Some(own.id()) != skipped) {
            if child.is_element() {
                self.element(child, skipped, &declared, out);
            } else if child.is_text() {
                for letter in child.text().unwrap_or_default().chars() {
                    match letter {
                        '&' => out.push_str("&amp;"),
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        '\r' => out.push_str("&#xD;"),
                        _ => out.push(letter),
                    }
                }
            }
        }
        out.push_str("</");
        out.push_str(name);
        out.push('>');
    }
}

fn prefix(name: &str) -> &str {
    name.split_once(':').map_or("", |(prefix, _)| prefix)
}

fn write_attribute(name: &str, value: &str, out: &mut String) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    escape(value, out);
    out.push('"');
}

/// Writes `value` as the canonical text of an attribute.
pub fn escape(value: &str, out: &mut String) {
    for letter in value.chars() {
        match letter {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#x9;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            _ => out.push(letter),
        }
    }
}

#[cfg(test)]
mod tests;
