//! The permissions of the requests that move an index to another tier (ADR 0517).

use rstest::rstest;

use super::{classify, cluster, index};
use crate::action::Access;

#[rstest]
#[case::to_warm(
    "POST",
    "/logs/_tier/warm",
    index("indices:admin/_tier/hot_to_warm", "logs", false)
)]
#[case::to_hot(
    "POST",
    "/logs/_tier/hot",
    index("indices:admin/_tier/warm_to_hot", "logs", false)
)]
#[case::cancel_a_move(
    "POST",
    "/_tier/_cancel/logs",
    index("indices:admin/_tier/cancel", "logs", false)
)]
#[case::moving("GET", "/logs/_tier", index("indices:admin/_tier/get", "logs", false))]
#[case::all_moving("GET", "/_tier/all", cluster(&["cluster:admin/_tier/all"]))]
fn moves_between_tiers_need_opensearchs_permissions(
    #[case] method: &str,
    #[case] path: &str,
    #[case] expected: Access,
) {
    assert_eq!(classify(method, path), expected);
}
