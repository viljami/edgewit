//! Indices searched from a snapshot, on a server without the `warm` role: how it refuses what cannot work.
//! `edgewit/tests/searchable_snapshots.rs` covers a server that has it.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/snapshots/searchable_snapshot/>

use rstest::rstest;

use crate::{call::refused, index::unique_name};

#[tokio::test]
async fn a_client_cannot_create_such_an_index() {
    let path = format!("/{}", unique_name("searchable"));
    let body = r#"{"settings":{"index.store.type":"remote_snapshot"}}"#;
    let reason = "cannot create index with index setting \"index.store.type\" set to \"remote_snapshot\". Store type \
                  can be set to \"remote_snapshot\" only when restoring a remote snapshot by using \"storage_type\": \
                  \"remote_snapshot\"";
    assert_eq!(
        refused("PUT", &path, Some(body)).await,
        (
            400,
            "illegal_argument_exception".to_owned(),
            reason.to_owned()
        )
    );
}

#[rstest]
#[case::another_type(
    "bogus",
    400,
    "illegal_argument_exception",
    "Invalid storage_type: bogus"
)]
#[case::on_the_nodes("local", 404, "repository_missing_exception", "[no-such] missing")]
#[case::in_the_repository(
    "remote_snapshot",
    404,
    "repository_missing_exception",
    "[no-such] missing"
)]
#[tokio::test]
async fn a_restore_reads_its_storage_type_first(
    #[case] storage: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let body = format!(r#"{{"storage_type":"{storage}"}}"#);
    assert_eq!(
        refused("POST", "/_snapshot/no-such/s/_restore", Some(&body)).await,
        (status, kind.to_owned(), reason.to_owned())
    );
}
