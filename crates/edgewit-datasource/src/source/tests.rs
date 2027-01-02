use rstest::rstest;
use serde_json::{Value, json};

use super::{Given, Login, Part, Source, given::own};
use crate::Fault;

const URI: &str = "http://metrics.example:9090";

fn given(body: &Value) -> Result<Given, Fault> {
    Given::read(body.as_object().expect("an object"))
}

fn made(body: &Value) -> Result<Source, Fault> {
    let source = given(body)?.whole("create")?;
    source.check()?;
    Ok(source)
}

fn source(properties: &Value) -> Source {
    made(&json!({"name": "pumps", "connector": "prometheus", "properties": properties}))
        .expect("a source")
}

fn told(made: Result<Source, Fault>) -> (bool, String) {
    let fault = made.expect_err("refused");
    assert_eq!(fault.status, 400);
    (fault.is_of_body, fault.details)
}

#[test]
fn a_source_says_all_but_its_secrets() {
    let whole = json!({
        "name": "Pumps-1", "description": "The cellar", "connector": "Prometheus", "allowedRoles": ["ops", 5],
        "properties": {"prometheus.uri": URI, "prometheus.auth.type": "basicauth",
                       "prometheus.auth.username": "test-user", "prometheus.auth.password": "changeme",
                       "alertmanager.auth.access_key": "a", "alertmanager.auth.secret_key": "b", "none": null, "n": 1},
        "status": "disabled"
    });
    assert_eq!(
        made(&whole).expect("a source").shown(),
        json!({
            "name": "Pumps-1", "description": "The cellar", "connector": "PROMETHEUS", "allowedRoles": ["ops", "5"],
            "properties": {"prometheus.uri": URI, "prometheus.auth.type": "basicauth", "n": "1"},
            "resultIndex": "query_execution_result_pumps-1", "status": "DISABLED"
        })
    );
    let least = source(&json!({"prometheus.uri": URI})).shown();
    assert_eq!(
        least,
        json!({
            "name": "pumps", "description": "", "connector": "PROMETHEUS", "allowedRoles": [],
            "properties": {"prometheus.uri": URI}, "resultIndex": "query_execution_result_pumps", "status": "ACTIVE"
        })
    );
}

#[rstest]
#[case::nothing(json!({}), "Datasource configuration error: name, connector cannot be null or empty.")]
#[case::no_name(json!({"connector": "prometheus", "name": null}), "Datasource configuration error: name cannot be null or empty.")]
#[case::no_connector(json!({"name": "x", "connector": null}), "Datasource configuration error: connector cannot be null or empty.")]
#[case::unknown(json!({"nope": 1}), "Unknown field: nope")]
#[case::other_connector(json!({"connector": "mysql"}), "No DataSourceType with name mysql found")]
#[case::spark(json!({"connector": "s3glue"}), "Edgewit has no connector [s3glue]: a data source is a [prometheus] server")]
#[case::first(json!({"name": "1bad", "connector": "prometheus"}), "DataSource Name: 1bad contains illegal characters. Allowed characters: a-zA-Z0-9_-*@.")]
#[case::space(json!({"name": "a b", "connector": "prometheus"}), "DataSource Name: a b contains illegal characters. Allowed characters: a-zA-Z0-9_-*@.")]
#[case::at(json!({"name": "a1@", "connector": "prometheus"}), "DataSource Name: a1@ contains illegal characters. Allowed characters: a-zA-Z0-9_-*@.")]
#[case::empty(json!({"name": "", "connector": "prometheus"}), "DataSource Name:  contains illegal characters. Allowed characters: a-zA-Z0-9_-*@.")]
#[case::status(json!({"status": "nope"}), "No DataSourceStatus with text nope found")]
#[case::roles(json!({"allowedRoles": "a"}), "[allowedRoles] must be a list of the names of roles")]
#[case::properties(json!({"properties": "a"}), "[properties] must be an object of texts")]
#[case::property(json!({"properties": {"a": []}}), "[a] must be a text")]
#[case::index(json!({"name": "x", "connector": "prometheus", "resultIndex": "a"}), "Result index must start with query_execution_result")]
#[case::letters(json!({"name": "x", "connector": "prometheus", "resultIndex": "query_execution_result_A"}), "Result index name has invalid character. Valid characters are a-z, 0-9, -(hyphen) and _(underscore).")]
fn a_body_that_is_no_source_is_refused(#[case] body: Value, #[case] why: &str) {
    assert_eq!(told(made(&body)), (true, why.to_owned()));
}

#[test]
fn a_long_index_is_refused() {
    let named = |length: usize| {
        let index = format!("{:a<length$}", "query_execution_result");
        made(
            &json!({"name": "x", "connector": "prometheus", "resultIndex": index, "properties": {"prometheus.uri": URI}}),
        )
    };
    named(255).expect("a source");
    let why = "Result index name size must contains less than 255 characters.";
    assert_eq!(told(named(256)), (true, why.to_owned()));
}

#[rstest]
#[case::no_address(json!({}), "Missing [prometheus.uri] fields in the connector properties.")]
#[case::basic(json!({"prometheus.auth.type": "BasicAuth"}), "Missing [prometheus.auth.password, prometheus.auth.username, prometheus.uri] fields in the connector properties.")]
#[case::aws(json!({"prometheus.uri": URI, "prometheus.auth.type": "awssigv4"}), "Missing [prometheus.auth.secret_key, prometheus.auth.access_key, prometheus.auth.region] fields in the connector properties.")]
#[case::other(json!({"prometheus.uri": URI, "prometheus.auth.type": "nope"}), "AUTH Type : nope is not supported with Prometheus Connector")]
#[case::alerts(json!({"prometheus.uri": URI, "alertmanager.auth.type": "basicauth", "alertmanager.auth.password": "changeme"}), "Missing [alertmanager.auth.username] fields in the connector properties.")]
fn a_source_has_what_its_server_needs(#[case] properties: Value, #[case] why: &str) {
    let body = json!({"name": "x", "connector": "prometheus", "properties": properties});
    assert_eq!(told(made(&body)), (false, why.to_owned()));
}

#[test]
fn a_long_address_is_refused() {
    let of = |length: usize| {
        let address = "h".repeat(length);
        made(
            &json!({"name": "x", "connector": "prometheus", "properties": {"prometheus.uri": address}}),
        )
    };
    of(1000).expect("a source");
    let why = "Fields [prometheus.uri] exceeds more than 1000 characters.";
    assert_eq!(told(of(1001)), (false, why.to_owned()));
}

#[test]
fn a_change_leaves_what_it_does_not_name() {
    let mut pumps = source(&json!({"prometheus.uri": URI, "a": "1"}));
    let changed = |pumps: &mut Source, body: Value| given(&body).expect("read").change(pumps);
    changed(
        &mut pumps,
        json!({"name": "pumps", "connector": "prometheus"}),
    )
    .expect("changed");
    assert_eq!(pumps, source(&json!({"prometheus.uri": URI, "a": "1"})));
    let body = json!({"properties": {"a": "2", "b": "3"}, "description": "New", "allowedRoles": ["ops"],
                      "resultIndex": "query_execution_result_z", "status": "disabled"});
    changed(&mut pumps, body).expect("changed");
    assert_eq!(
        pumps.shown(),
        json!({
            "name": "pumps", "description": "New", "connector": "PROMETHEUS", "allowedRoles": ["ops"],
            "properties": {"prometheus.uri": URI, "a": "2", "b": "3"}, "resultIndex": "query_execution_result_z",
            "status": "DISABLED"
        })
    );
    changed(&mut pumps, json!({"status": "active"})).expect("changed");
    assert!(pumps.is_active);
    let refused = changed(&mut pumps, json!({"resultIndex": "zz"})).expect_err("refused");
    assert_eq!(
        refused,
        Fault::bad("Result index must start with query_execution_result")
    );
    assert_eq!(
        given(&json!({})).expect("read").name(),
        Err(Fault::of_body("Name is a required field."))
    );
    assert_eq!(given(&json!({"name": "a"})).expect("read").name(), Ok("a"));
}

#[test]
fn the_own_indices_are_no_source_to_change() {
    assert_eq!(own("pumps", "delete"), Ok(()));
    let fault = own("@opensearch", "delete").expect_err("refused");
    assert_eq!(fault.kind, "ActionRequestValidationException");
    assert_eq!(
        fault.details,
        "Validation Failed: 1: Not allowed to delete datasource with name : @opensearch;"
    );
    let body = json!({"name": "@opensearch", "connector": "prometheus"});
    let fault = given(&body)
        .and_then(|given| given.whole("create"))
        .expect_err("refused");
    assert_eq!(
        fault.details,
        "Validation Failed: 1: Not allowed to create datasource with name : @opensearch;"
    );
}

#[test]
fn a_source_is_asked_by_the_roles_that_it_allows() {
    let mut pumps = source(&json!({"prometheus.uri": URI}));
    let roles = |names: &[&str]| {
        names
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>()
    };
    pumps.allowed_roles = roles(&["ops", "night"]);
    for allowed in [&["ops"][..], &["x", "night"], &["all_access"]] {
        assert_eq!(pumps.admit(Some(&roles(allowed))), Ok(()));
    }
    assert_eq!(pumps.admit(None), Ok(()));
    let fault = pumps
        .admit(Some(&roles(&["readall"])))
        .expect_err("refused");
    assert_eq!(
        (fault.status, fault.kind),
        (403, "OpenSearchSecurityException")
    );
    assert_eq!(
        fault.details,
        "User is not authorized to access datasource pumps. User should be mapped to any of the roles in [ops, night] for access."
    );
    pumps.is_active = false;
    let fault = pumps.admit(None).expect_err("refused");
    assert_eq!(
        (fault.status, fault.kind),
        (400, "DatasourceDisabledException")
    );
    assert_eq!(fault.details, "Datasource pumps is disabled.");
}

#[test]
fn each_part_of_a_server_can_be_elsewhere() {
    let one = source(&json!({"prometheus.uri": "http://a/"}));
    let parts = [Part::Queries, Part::Ruler, Part::Alertmanager];
    assert_eq!(
        parts.map(|part| one.address(part)),
        ["http://a", "http://a", "http://a/alertmanager"]
    );
    assert_eq!(one.addresses(), ["http://a/"]);
    let three = source(
        &json!({"prometheus.uri": "http://a", "prometheus.ruler.uri": "http://r/", "alertmanager.uri": "http://m"}),
    );
    assert_eq!(
        parts.map(|part| three.address(part)),
        ["http://a", "http://r", "http://m"]
    );
    assert_eq!(three.addresses(), ["http://a", "http://r/", "http://m"]);
}

#[test]
fn a_server_is_signed_in_to_as_the_source_says() {
    let open = source(&json!({"prometheus.uri": URI}));
    assert!(open.login(Part::Queries).is_none());
    let basic = json!({
        "prometheus.uri": URI, "prometheus.auth.type": "basicauth", "prometheus.auth.username": "test-user",
        "prometheus.auth.password": "changeme"
    });
    let login = Login::Basic {
        name: "test-user",
        password: "changeme",
    };
    for part in [Part::Queries, Part::Ruler, Part::Alertmanager] {
        assert!(source(&basic).login(part) == Some(login));
    }
    let mut both = basic;
    both["alertmanager.uri"] = "http://m".into();
    both["alertmanager.auth.type"] = "AwsSigV4Auth".into();
    both["alertmanager.auth.region"] = "eu-north-1".into();
    both["alertmanager.auth.access_key"] = "test-access".into();
    both["alertmanager.auth.secret_key"] = "test-secret".into();
    let aws = Login::Aws {
        region: "eu-north-1",
        access_key: "test-access",
        secret_key: "test-secret",
    };
    assert!(source(&both).login(Part::Alertmanager) == Some(aws));
    assert!(source(&both).login(Part::Queries) == Some(login));
    both.as_object_mut()
        .expect("properties")
        .remove("alertmanager.uri");
    assert!(source(&both).login(Part::Alertmanager) == Some(login));
}
