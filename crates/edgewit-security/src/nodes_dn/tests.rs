use rstest::rstest;

use super::*;

#[rstest]
#[case(&["CN=node"], "CN=node", true)]
#[case(&["CN=node"], "CN=node2", false)]
#[case(&["CN=a", "cn=NODE,o=x"], "CN=node,O=X", true)]
#[case(&["CN=*.example.com,O=X"], "CN=a.EXAMPLE.com,O=X", true)]
#[case(&["CN=*.example.com,O=X"], "CN=a.example.com,O=Y", false)]
#[case(&["CN=node?"], "CN=node1", true)]
#[case(&["CN=node?"], "CN=node", false)]
// A name counts with or without its spaces, a pattern only as it is.
#[case(&["CN=a,O=MyOrg"], "CN=a,O=My Org", true)]
#[case(&["CN=a,O=My Org"], "CN=a,O=My Org", true)]
#[case(&["CN=a, O=My Org"], "CN=a,O=My Org", false)]
#[case(&["/CN=node\\d+/"], "CN=NODE12", true)]
#[case(&["/CN=\\S+/"], "CN=node", true)]
#[case(&["/CN=node\\d+/"], "CN=node1x", false)]
#[case(&["/CN=(/"], "CN=(", false)]
#[case(&[], "CN=node", false)]
#[case(&["CN=node"], "", false)]
fn a_certificate_is_known_by_its_name(
    #[case] patterns: &[&str],
    #[case] subject: &str,
    #[case] expected: bool,
) {
    let patterns: Vec<String> = patterns.iter().map(|&text| text.to_owned()).collect();
    assert_eq!(Names::new(&patterns).has(subject), expected);
}

const META: &str = "_meta: {type: nodesdn, config_version: 2}\n";

#[test]
fn the_file_holds_entries() {
    let text = format!("{META}other:\n  nodes_dn: ['CN=a', 'CN=*.b']\nnone:\n");
    let entries = parse(&text).unwrap();
    assert_eq!(entries["other"].nodes_dn, ["CN=a", "CN=*.b"]);
    assert_eq!(entries["none"], Entry::default());
    let stored = serde_json::to_value(&entries).unwrap();
    assert_eq!(from_value(stored).unwrap(), entries);
}

#[rstest]
#[case(
    "a:\n  nodes: []\n",
    "nodes_dn.yml: nodesdn [a]: unknown field `nodes`, expected `nodes_dn`"
)]
#[case(
    "a:\n  nodes_dn: CN=a\n",
    "nodes_dn.yml: nodesdn [a]: invalid type: string \"CN=a\", expected a sequence"
)]
fn a_wrong_file_is_refused(#[case] entries: &str, #[case] expected: &str) {
    let refused = parse(&format!("{META}{entries}")).unwrap_err();
    assert_eq!(refused.to_string(), expected);
}

#[test]
fn a_file_of_something_else_is_refused() {
    let refused = parse("_meta: {type: roles, config_version: 2}\n").unwrap_err();
    let expected = "nodes_dn.yml: _meta.type is \"roles\", expected \"nodesdn\"";
    assert_eq!(refused.to_string(), expected);
}
