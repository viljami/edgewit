use rstest::rstest;
use serde_json::{Value, json};

use super::Table;
use crate::ip2geo::database::Manifest;

fn manifest(db_name: &str) -> Manifest {
    Manifest {
        url: "https://example.com/db.zip".to_owned(),
        db_name: db_name.to_owned(),
        sha256_hash: String::new(),
        valid_for_in_days: None,
        updated_at: 0,
        provider: String::new(),
    }
}

/// An archive with the file `db.csv`, which is not packed.
fn archive(content: &str) -> Vec<u8> {
    let mut archive = b"PK\x03\x04".to_vec();
    archive.extend([0; 14]);
    let size = u32::try_from(content.len()).unwrap().to_le_bytes();
    archive.extend([size, size].concat());
    archive.extend([6, 0, 0, 0]);
    archive.extend(b"db.csv");
    archive.extend(content.as_bytes());
    archive.extend(b"PK\x05\x06");
    archive
}

#[test]
fn a_line_is_a_network_and_what_is_known_of_it() {
    let archive = archive(
        "\"network\",city,\"place\"\r\n1.1.1.0/24,\"Port, \"\"North\"\"\",\"1,2\"\r\n2001:db8::/32, ,x\n",
    );
    let table = Table::open(archive.as_slice(), &manifest("db.csv")).unwrap();
    assert_eq!(table.fields(), ["city", "place"]);
    let places: Vec<(String, Value)> = table
        .map(|place| place.map(|place| (place.network, place.known.into())))
        .collect::<Result<_, _>>()
        .unwrap();
    let wanted = [
        (
            "1.1.1.0/24".to_owned(),
            json!({"city": "Port, \"North\"", "place": "1,2"}),
        ),
        ("2001:db8::/32".to_owned(), json!({"place": "x"})),
    ];
    assert_eq!(places, wanted);
}

#[rstest]
#[case::empty("", "geoip database is empty")]
#[case::one_field(
    "network\n1.1.1.0/24\n",
    "geoip database should have at least two fields"
)]
#[case::short_line(
    "network,a\n1.1.1.0/24\n",
    "the line of [1.1.1.0/24] has 1 fields instead of 2"
)]
#[case::long_line(
    "network,a\n1.1.1.0/24,b,c\n",
    "the line of [1.1.1.0/24] has 3 fields instead of 2"
)]
fn a_table_that_cannot_be_used_says_why(#[case] content: &str, #[case] why: &str) {
    let archive = archive(content);
    let read = Table::open(archive.as_slice(), &manifest("db.csv"))
        .and_then(Iterator::collect::<Result<Vec<_>, _>>);
    assert_eq!(read, Err(why.to_owned()));
}

#[test]
fn a_table_is_in_the_archive() {
    let why = Table::open(archive("a,b").as_slice(), &manifest("other.csv")).err();
    let wanted =
        "database file [other.csv] does not exist in the zip file [https://example.com/db.zip]";
    assert_eq!(why.as_deref(), Some(wanted));
}
