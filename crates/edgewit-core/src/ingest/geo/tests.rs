//! Databases, against what OpenSearch 3.10.1 reads from the same files.

use std::{fs, path::Path};

use edgewit_testkit_mmdb::database;
use rstest::rstest;
use serde_json::{Value, json};

use super::{Databases, Kind};

/// Writes `Test-City.mmdb`, `Test-Country.mmdb` and `Test-ASN.mmdb` into `dir`.
pub(in crate::ingest) fn write(dir: &Path) {
    let place =
        |code: &str, name: &str| json!({"iso_code": code, "names": {"en": name, "de": "?"}});
    let geo = [
        (
            "81.2.69.0/24",
            json!({
                "continent": {"names": {"en": "Europe"}}, "country": place("GB", "United Kingdom"),
                "subdivisions": [place("ENG", "England"), place("OXF", "Oxfordshire")],
                "city": {"names": {"en": "Abingdon"}},
                "location": {"latitude": 51.7095, "longitude": -1.3614, "time_zone": "Europe/London"},
            }),
        ),
        (
            "8.8.8.0/24",
            json!({"country": place("US", "United States"), "location": {"latitude": 37.5}}),
        ),
        (
            "9.9.9.9/32",
            json!({"registered_country": place("US", "United States")}),
        ),
        (
            "2001:db8::/33",
            json!({"country": {"names": {"en": "Nowhere"}}, "subdivisions": [{"iso_code": "X", "names": {"de": "Y"}}]}),
        ),
    ];
    let asn = [
        (
            "81.2.64.0/18",
            json!({"autonomous_system_number": 20712, "autonomous_system_organization": "Andrews & Arnold Ltd"}),
        ),
        (
            "2001:4860:4840::/42",
            json!({"autonomous_system_number": 15169}),
        ),
    ];
    for (kind, networks) in [
        ("Test-City", &geo[..]),
        ("Test-Country", &geo[..]),
        ("Test-ASN", &asn[..]),
    ] {
        fs::write(dir.join(format!("{kind}.mmdb")), database(kind, networks)).unwrap();
    }
}

#[rstest]
#[case::everything("Test-City", "81.2.69.142", Some(json!({
    "ip": "81.2.69.142", "continent_name": "Europe", "country_name": "United Kingdom", "country_iso_code": "GB",
    "region_iso_code": "GB-OXF", "region_name": "Oxfordshire", "city_name": "Abingdon", "timezone": "Europe/London",
    "location": {"lat": 51.7095, "lon": -1.3614}})))]
#[case::half_a_location("Test-City", "8.8.8.8", Some(json!({
    "ip": "8.8.8.8", "country_name": "United States", "country_iso_code": "US"})))]
#[case::no_country("Test-City", "9.9.9.9", Some(json!({"ip": "9.9.9.9"})))]
#[case::a_region_without_a_country_code("Test-City", "2001:db8::1", Some(json!({"ip": "2001:db8::1", "country_name": "Nowhere"})))]
#[case::unknown("Test-City", "1.1.1.1", None)]
#[case::a_network("Test-ASN", "81.2.69.142", Some(json!({
    "ip": "81.2.69.142", "asn": 20712, "organization_name": "Andrews & Arnold Ltd", "network": "81.2.64.0/18"})))]
#[case::a_network_as_java_writes_it("Test-ASN", "2001:4860:4860::8888", Some(json!({
    "ip": "2001:4860:4860::8888", "asn": 15169, "network": "2001:4860:4840:0:0:0:0:0/42"})))]
fn an_address_has_the_fields_of_its_entry(
    #[case] name: &str,
    #[case] address: &str,
    #[case] expected: Option<Value>,
) {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path());
    let database = Databases::new(dir.path())
        .open(&format!("{name}.mmdb"))
        .unwrap()
        .unwrap();
    let found = database.lookup(address.parse().unwrap()).unwrap();
    assert_eq!(found.map(Value::Object), expected);
}

#[test]
fn the_end_of_its_type_tells_what_a_database_has() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path());
    let databases = Databases::new(dir.path());
    for (name, kind) in [
        ("Test-City.mmdb", Kind::City),
        ("Test-Country.mmdb", Kind::Country),
        ("Test-ASN.mmdb", Kind::Asn),
    ] {
        let database = databases.open(name).unwrap().unwrap();
        assert_eq!(database.kind(), kind);
        assert_eq!(
            format!("{database:?}"),
            format!("Database(\"{}\")", name.trim_end_matches(".mmdb"))
        );
    }
}

/// Only the files of the directory are databases, and a name cannot lead out of it.
#[test]
fn a_file_that_is_no_database_is_not_opened() {
    let dir = tempfile::tempdir().unwrap();
    let inside = dir.path().join("inside");
    fs::create_dir(&inside).unwrap();
    fs::create_dir(inside.join("dir.mmdb")).unwrap();
    write(dir.path());
    fs::copy(dir.path().join("Test-City.mmdb"), inside.join("city.txt")).unwrap();
    let databases = Databases::new(&inside);
    let absolute = dir.path().join("Test-City.mmdb");
    for name in [
        "Test-City.mmdb",
        "../Test-City.mmdb",
        absolute.to_str().unwrap(),
        "dir.mmdb",
        "city.txt",
        "",
    ] {
        assert!(databases.open(name).unwrap().is_none(), "{name}");
    }
    assert!(
        Databases::default()
            .open("Test-City.mmdb")
            .unwrap()
            .is_none()
    );

    fs::write(inside.join("bad.mmdb"), "hello").unwrap();
    let lite = database("Test-City-Lite", &[]);
    fs::write(inside.join("lite.mmdb"), lite).unwrap();
    let refused = |name: &str| databases.open(name).unwrap_err().reason;
    assert!(refused("bad.mmdb").starts_with("cannot read the database file [bad.mmdb]: "));
    assert_eq!(
        refused("lite.mmdb"),
        "Unsupported database type [Test-City-Lite]"
    );
}
