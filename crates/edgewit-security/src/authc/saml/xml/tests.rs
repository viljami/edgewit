//! The canonical forms in the files are those that libxml2 writes.

use rstest::rstest;

use super::*;

const ODD: &str = include_str!("../response/tests/odd.xml");
const ASSERTION: (&str, &str) = ("urn:oasis:names:tc:SAML:2.0:assertion", "Assertion");

fn more() -> Form {
    Form::Exclusive(vec!["samlp".to_owned(), "xs".to_owned(), "none".to_owned()])
}

#[rstest]
#[case::exclusive(
    Form::Exclusive(Vec::new()),
    false,
    include_str!("tests/exclusive.txt")
)]
#[case::with_more_prefixes(more(), false, include_str!("tests/exclusive_more.txt"))]
#[case::inclusive(Form::Inclusive, true, include_str!("tests/inclusive.txt"))]
fn canonical_xml_is_that_of_others(
    #[case] form: Form,
    #[case] whole: bool,
    #[case] expected: &str,
) {
    let document = read(ODD).expect("XML");
    let root = document.root_element();
    let element = if whole {
        root
    } else {
        only(root, ASSERTION).expect("an assertion")
    };
    assert_eq!(form.write(element, None), expected);
}

/// The examples of the specifications that XML in SAML may be like.
#[rstest]
#[case::empty_elements(r"<a  ><b /></a  >", "<a><b></b></a>")]
#[case::attributes_in_order(
    r#"<e a:y="1" b="2" a="3" b:x="4" xmlns:b="http://a" xmlns:a="http://b" xmlns="http://c"/>"#,
    r#"<e xmlns="http://c" xmlns:a="http://b" xmlns:b="http://a" a="3" b="2" b:x="4" a:y="1"></e>"#
)]
#[case::a_default_that_ends(
    r#"<a xmlns="urn:a"><b xmlns=""><c xmlns=""/></b></a>"#,
    r#"<a xmlns="urn:a"><b xmlns=""><c></c></b></a>"#
)]
#[case::a_namespace_only_once(
    r#"<a:a xmlns:a="urn:a"><a:b xmlns:a="urn:a"/><a:b xmlns:a="urn:b"/></a:a>"#,
    r#"<a:a xmlns:a="urn:a"><a:b></a:b><a:b xmlns:a="urn:b"></a:b></a:a>"#
)]
#[case::an_attribute_of_xml(r#"<a xml:lang="fi">ä</a>"#, r#"<a xml:lang="fi">ä</a>"#)]
#[case::letters_that_stand_for_themselves(
    "<a b='&#13;&gt;\"'>&#13;&quot;&gt;</a>",
    "<a b=\"&#xD;>&quot;\">&#xD;\"&gt;</a>"
)]
#[case::comments("<a>b<!-- c -->d</a>", "<a>bd</a>")]
fn xml_is_written_in_one_way(#[case] text: &str, #[case] expected: &str) {
    let document = read(text).expect("XML");
    let form = Form::Exclusive(Vec::new());
    assert_eq!(form.write(document.root_element(), None), expected);
}

#[test]
fn only_the_prefixes_asked_for_are_added() {
    let document = read(r#"<a xmlns:b="urn:b" xmlns:c="urn:c"/>"#).expect("XML");
    let form = Form::Exclusive(vec!["c".to_owned()]);
    let written = form.write(document.root_element(), None);
    assert_eq!(written, r#"<a xmlns:c="urn:c"></a>"#);
}

#[test]
fn the_default_namespace_can_be_asked_for() {
    let text = r##"<p:a xmlns="urn:a" xmlns:p="urn:p"><m xmlns:e="http://www.w3.org/2001/10/xml-exc-c14n#" Algorithm="http://www.w3.org/2001/10/xml-exc-c14n#"><e:InclusiveNamespaces PrefixList="#default  p"/></m></p:a>"##;
    let document = read(text).expect("XML");
    let root = document.root_element();
    let form = Form::of(root.first_child().expect("a method"));
    let expected = Form::Exclusive(vec![String::new(), "p".to_owned()]);
    assert_eq!(form, Ok(expected));
    let written = form.expect("a form").write(root, None);
    assert!(
        written.starts_with(r#"<p:a xmlns="urn:a" xmlns:p="urn:p"><m"#),
        "{written}"
    );
}

#[rstest]
#[case::broken("<a>", "it is not readable XML")]
#[case::entities("<!DOCTYPE a [<!ENTITY b \"c\">]><a>&b;</a>", "it is not readable XML")]
#[case::instructions("<a><?b c?></a>", "a processing instruction")]
#[case::ids(r#"<a ID="1"><b ID="1"/></a>"#, "the same ID")]
fn xml_that_says_more_is_refused(#[case] text: &str, #[case] why: &str) {
    let refusal = read(text).expect_err("refused");
    assert!(refusal.contains(why), "{refusal}");
}

#[test]
fn a_document_is_not_endless() {
    let many = |count: usize| format!("<a>{}</a>", "<b/>".repeat(count));
    assert!(read(&many(40_000)).is_ok());
    assert!(read(&many(60_000)).is_err());
}

/// Anyone may send a document, and what comes next takes stack and time for these.
#[rstest]
#[case::deep(&"<a>".repeat(DEEPEST), &"</a>".repeat(DEEPEST), true)]
#[case::too_deep(&"<a>".repeat(DEEPEST + 1), &"</a>".repeat(DEEPEST + 1), false)]
#[case::far_too_deep(&"<a>".repeat(30_000), &"</a>".repeat(30_000), false)]
#[case::many_namespaces(&format!("<a{}>", declared(NAMESPACES, "")), "</a>", true)]
#[case::too_many_namespaces(&format!("<a{}>", declared(NAMESPACES + 1, "")), "</a>", false)]
#[case::in_values_with_the_other_quote(&format!("<a{}>", declared(NAMESPACES + 1, "\"")), "</a>", false)]
#[case::the_same_again(&"<a xmlns:b='c'/>".repeat(1000).replacen("/>", ">", 1), "</a>", true)]
fn a_document_that_is_slow_to_write_is_refused(
    #[case] start: &str,
    #[case] end: &str,
    #[case] is_read: bool,
) {
    let text = format!("{start}{end}");
    assert_eq!(read(&text).map(|_| ()).is_ok(), is_read);
}

/// `count` namespaces, each with `more` at the start of its name.
fn declared(count: usize, more: &str) -> String {
    let all = (0..count).map(|n| format!(" xmlns:p{n}='{more}{n}'"));
    all.collect()
}
