//! `geoip`, against what OpenSearch 3.10.1 answers.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::{Flow, reading::parse, tests::document};
use crate::ingest::{
    Stores,
    geo::{Databases, tests::write},
    processor::Env,
};

/// The field `geoip` that the processor with `options` writes for the field `a`, `null` for none.
fn run(options: &Value, a: &Value) -> Result<Value, String> {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path());
    let mut all = json!({"field": "a", "database_file": "Test-City.mmdb"});
    all.as_object_mut()
        .unwrap()
        .extend(options.as_object().unwrap().clone());
    let processor = parse(
        "geoip",
        &all,
        &Stores {
            databases: Databases::new(dir.path()),
            ..Stores::default()
        },
    )
    .map_err(|error| error.reason)?;
    let mut doc = document(&json!({"a": a}));
    let mut env = Env::new(&|_| None);
    let flow = processor
        .step
        .run(&mut doc, &mut env)
        .map_err(|error| error.reason)?;
    assert_eq!(flow, Flow::Continue);
    Ok(doc.ctx().get("geoip").cloned().unwrap_or_default())
}

#[rstest]
#[case::the_defaults(json!({}), json!("81.2.69.142"), json!({
    "continent_name": "Europe", "country_name": "United Kingdom", "country_iso_code": "GB", "region_iso_code": "GB-OXF",
    "region_name": "Oxfordshire", "city_name": "Abingdon", "location": {"lat": 51.7095, "lon": -1.3614}}))]
#[case::the_defaults_of_a_country(json!({"database_file": "Test-Country.mmdb"}), json!("81.2.69.142"), json!({
    "continent_name": "Europe", "country_name": "United Kingdom", "country_iso_code": "GB"}))]
#[case::the_defaults_of_a_network(json!({"database_file": "Test-ASN.mmdb"}), json!("81.2.69.142"), json!({
    "ip": "81.2.69.142", "asn": 20712, "organization_name": "Andrews & Arnold Ltd", "network": "81.2.64.0/18"}))]
#[case::chosen_in_any_case(json!({"properties": ["IP", "TimeZone"]}), json!("81.2.69.142"),
    json!({"ip": "81.2.69.142", "timezone": "Europe/London"}))]
#[case::none_chosen(json!({"properties": []}), json!("81.2.69.142"), json!(null))]
#[case::nothing_to_say(json!({}), json!("9.9.9.9"), json!(null))]
#[case::unknown(json!({}), json!("127.0.0.1"), json!(null))]
#[case::ipv4_in_ipv6(json!({"properties": ["ip"]}), json!("::ffff:8.8.8.8"), json!({"ip": "8.8.8.8"}))]
#[case::with_a_zone(json!({"properties": ["ip"]}), json!("2001:db8::1%eth0"), json!({"ip": "2001:db8::1"}))]
#[case::the_first_known(json!({"properties": ["country_iso_code"]}), json!(["127.0.0.1", "8.8.8.8", 5]), json!({"country_iso_code": "US"}))]
#[case::each(json!({"properties": ["country_iso_code"], "first_only": false}), json!(["81.2.69.1", "127.0.0.1", "8.8.8.8"]),
    json!([{"country_iso_code": "GB"}, null, {"country_iso_code": "US"}]))]
#[case::each_unknown(json!({"first_only": false}), json!(["127.0.0.1"]), json!(null))]
#[case::no_address(json!({}), json!([]), json!(null))]
#[case::a_null_left_alone(json!({"ignore_missing": true}), json!(null), json!(null))]
fn the_fields_are_those_of_opensearch(
    #[case] options: Value,
    #[case] a: Value,
    #[case] expected: Value,
) {
    assert_eq!(run(&options, &a), Ok(expected));
}

#[rstest]
#[case(json!({}), json!("www.google.com"), "'www.google.com' is not an IP string literal.")]
#[case(json!({}), json!("8.8.8.8%eth0"), "'8.8.8.8%eth0' is not an IP string literal.")]
#[case(json!({}), json!("::ffff:8.8.8.8%1"), "'::ffff:8.8.8.8%1' is not an IP string literal.")]
#[case(json!({}), json!("2001:db8::1%"), "'2001:db8::1%' is not an IP string literal.")]
#[case(json!({}), json!("08.8.8.8"), "'08.8.8.8' is not an IP string literal.")]
#[case(json!({}), json!(["x"]), "'x' is not an IP string literal.")]
#[case(json!({}), json!([5]), "array in field [a] should only contain strings")]
#[case(json!({}), json!(5), "field [a] should contain only string or array of strings")]
#[case(json!({}), json!(null), "field [a] is null, cannot extract geoip information.")]
#[case(json!({"field": "b"}), json!("8.8.8.8"), "field [b] not present as part of path [b]")]
#[case(json!({"database_file": "x.mmdb"}), json!("8.8.8.8"), "[database_file] database file [x.mmdb] doesn't exist")]
#[case(json!({"properties": ["ip", "asn"]}), json!("8.8.8.8"),
    "[properties] illegal property value [asn]. valid values are [IP, COUNTRY_ISO_CODE, COUNTRY_NAME, CONTINENT_NAME, REGION_ISO_CODE, REGION_NAME, CITY_NAME, TIMEZONE, LOCATION]")]
#[case(json!({"database_file": "Test-Country.mmdb", "properties": ["city_name"]}), json!("8.8.8.8"),
    "[properties] illegal property value [city_name]. valid values are [IP, COUNTRY_ISO_CODE, COUNTRY_NAME, CONTINENT_NAME]")]
#[case(json!({"database_file": "Test-ASN.mmdb", "properties": ["city_name"]}), json!("8.8.8.8"),
    "[properties] illegal property value [city_name]. valid values are [IP, ASN, ORGANIZATION_NAME, NETWORK]")]
fn what_cannot_be_looked_up_is_refused(
    #[case] options: Value,
    #[case] a: Value,
    #[case] reason: &str,
) {
    assert_eq!(run(&options, &a), Err(reason.to_owned()));
}

/// Without the option, the file is OpenSearch's.
#[test]
fn the_default_database_is_the_city_one() {
    let refused = parse("geoip", &json!({"field": "a"}), &Stores::default()).unwrap_err();
    assert_eq!(
        refused.reason,
        "[database_file] database file [GeoLite2-City.mmdb] doesn't exist"
    );
}
