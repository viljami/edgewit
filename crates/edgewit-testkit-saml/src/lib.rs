//! A SAML identity provider for tests, with a key made when the test runs: its metadata, and its signed answers about the
//! user `ann` with the roles `ops` and `dev`.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use rcgen::{CertificateParams, KeyPair};
use ring::{
    digest::{SHA256, digest},
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair},
};

/// The provider's entity id, and that of the service it answers.
pub const ISSUER: &str = "http://idp.example/meta";
pub const SERVICE: &str = "edgewit-sp";

/// Where Dashboards is, and where it takes answers.
pub const DASHBOARDS: &str = "http://localhost:5601";
pub const ADDRESS: &str = "http://localhost:5601/_opendistro/_security/saml/acs";

/// Where [`Provider::sign`] puts the signature.
pub const SIGNATURE: &str = "{signature}";

/// An answer to the request `request`, or to none, that counts from `from` until `until`. It is not signed yet.
///
/// Its assertion is written in the canonical form (exclusive, <https://www.w3.org/TR/xml-exc-c14n/>), and must stay so when
/// a test changes it.
#[must_use]
pub fn answer(request: Option<&str>, (from, until): (&str, &str)) -> String {
    let request = request.map_or(String::new(), |id| format!(r#" InResponseTo="{id}""#));
    format!(
        r#"<samlp:Response xmlns:samlp="urn:oasis:names:tc:SAML:2.0:protocol" ID="_response" Version="2.0" IssueInstant="{from}" Destination="{ADDRESS}"{request}><samlp:Status><samlp:StatusCode Value="urn:oasis:names:tc:SAML:2.0:status:Success"></samlp:StatusCode></samlp:Status><saml:Assertion xmlns:saml="urn:oasis:names:tc:SAML:2.0:assertion" ID="_assertion" IssueInstant="{from}" Version="2.0"><saml:Issuer>{ISSUER}</saml:Issuer>{SIGNATURE}<saml:Subject><saml:NameID Format="urn:oasis:names:tc:SAML:1.1:nameid-format:unspecified">ann</saml:NameID><saml:SubjectConfirmation Method="urn:oasis:names:tc:SAML:2.0:cm:bearer"><saml:SubjectConfirmationData{request} NotOnOrAfter="{until}" Recipient="{ADDRESS}"></saml:SubjectConfirmationData></saml:SubjectConfirmation></saml:Subject><saml:Conditions NotBefore="{from}" NotOnOrAfter="{until}"><saml:AudienceRestriction><saml:Audience>{SERVICE}</saml:Audience></saml:AudienceRestriction></saml:Conditions><saml:AuthnStatement AuthnInstant="{from}" SessionIndex="_session"></saml:AuthnStatement><saml:AttributeStatement><saml:Attribute Name="roles"><saml:AttributeValue>ops</saml:AttributeValue><saml:AttributeValue>dev</saml:AttributeValue></saml:Attribute><saml:Attribute Name="mail"><saml:AttributeValue>ann@example.org</saml:AttributeValue></saml:Attribute></saml:AttributeStatement></saml:Assertion></samlp:Response>"#
    )
}

pub struct Provider {
    pair: EcdsaKeyPair,
    /// Its certificate, DER in base64.
    pub certificate: String,
}

impl Provider {
    /// A provider with a new key.
    ///
    /// # Panics
    ///
    /// No key can be made.
    #[must_use]
    pub fn generate() -> Self {
        let (kind, random) = (&ECDSA_P256_SHA256_FIXED_SIGNING, SystemRandom::new());
        let key = EcdsaKeyPair::generate_pkcs8(kind, &random).expect("a key");
        let pair = EcdsaKeyPair::from_pkcs8(kind, key.as_ref(), &random).expect("the key");
        let key = KeyPair::try_from(key.as_ref()).expect("the key");
        let certificate = CertificateParams::new(vec!["idp.example".to_owned()])
            .and_then(|params| params.self_signed(&key))
            .expect("a certificate");
        Self {
            pair,
            certificate: STANDARD.encode(certificate.der()),
        }
    }

    /// What the provider publishes about itself.
    #[must_use]
    pub fn metadata(&self) -> String {
        let certificate = &self.certificate;
        format!(
            r#"<md:EntityDescriptor xmlns:md="urn:oasis:names:tc:SAML:2.0:metadata" entityID="{ISSUER}"><md:IDPSSODescriptor protocolSupportEnumeration="urn:oasis:names:tc:SAML:2.0:protocol"><md:KeyDescriptor use="signing"><ds:KeyInfo xmlns:ds="http://www.w3.org/2000/09/xmldsig#"><ds:X509Data><ds:X509Certificate>
{certificate}
</ds:X509Certificate></ds:X509Data></ds:KeyInfo></md:KeyDescriptor><md:SingleLogoutService Binding="urn:oasis:names:tc:SAML:2.0:bindings:HTTP-Redirect" Location="http://idp.example/slo"/><md:SingleSignOnService Binding="urn:oasis:names:tc:SAML:2.0:bindings:HTTP-POST" Location="http://idp.example/post"/><md:SingleSignOnService Binding="urn:oasis:names:tc:SAML:2.0:bindings:HTTP-Redirect" Location="http://idp.example/sso"/></md:IDPSSODescriptor></md:EntityDescriptor>"#
        )
    }

    /// The `answer` with a signature of its assertion.
    ///
    /// # Panics
    ///
    /// It has no assertion.
    #[must_use]
    pub fn sign(&self, answer: &str) -> String {
        const END: &str = "</saml:Assertion>";
        let start = answer.find("<saml:Assertion ").expect("an assertion");
        let end = answer.rfind(END).expect("its end") + END.len();
        let content = answer[start..end].replace(SIGNATURE, "");
        let sum = STANDARD.encode(digest(&SHA256, content.as_bytes()));
        let info = format!(
            r##"<ds:SignedInfo xmlns:ds="http://www.w3.org/2000/09/xmldsig#"><ds:CanonicalizationMethod Algorithm="http://www.w3.org/2001/10/xml-exc-c14n#"></ds:CanonicalizationMethod><ds:SignatureMethod Algorithm="http://www.w3.org/2001/04/xmldsig-more#ecdsa-sha256"></ds:SignatureMethod><ds:Reference URI="#_assertion"><ds:Transforms><ds:Transform Algorithm="http://www.w3.org/2000/09/xmldsig#enveloped-signature"></ds:Transform><ds:Transform Algorithm="http://www.w3.org/2001/10/xml-exc-c14n#"></ds:Transform></ds:Transforms><ds:DigestMethod Algorithm="http://www.w3.org/2001/04/xmlenc#sha256"></ds:DigestMethod><ds:DigestValue>{sum}</ds:DigestValue></ds:Reference></ds:SignedInfo>"##
        );
        let made = self.pair.sign(&SystemRandom::new(), info.as_bytes());
        let value = STANDARD.encode(made.expect("a signature"));
        let signature = format!(
            r#"<ds:Signature xmlns:ds="http://www.w3.org/2000/09/xmldsig#">{info}<ds:SignatureValue>{value}</ds:SignatureValue></ds:Signature>"#
        );
        answer.replace(SIGNATURE, &signature)
    }
}
