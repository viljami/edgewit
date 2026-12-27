use rstest::rstest;

use super::*;

/// OpenSearch 3.10.1's words.
#[rstest]
#[case::by(
    "by",
    "x",
    "Invalid value 'x' for throttling.by: throttling.by must be one of [username, role] when set but was 'x'"
)]
#[case::text(
    NODE,
    "a",
    "Invalid value 'a' for throttling.node_limit: Failed to parse value [a] for setting [node_limit]"
)]
#[case::negative(
    NODE,
    "-1",
    "Invalid value '-1' for throttling.node_limit: throttling.node_limit must be non-negative but was -1"
)]
#[case::shared(
    SHARED,
    "-2",
    "Invalid value '-2' for throttling.shared_limit: throttling.shared_limit must be non-negative but was -2"
)]
#[case::unknown("x", "1", "Unknown throttle setting: x")]
fn a_value_that_is_none_is_refused(#[case] key: &str, #[case] text: &str, #[case] reason: &str) {
    let refused = Throttling::default().set(key, Some(text));
    assert_eq!(
        refused.map_err(|refused| refused.reason),
        Err(reason.to_owned())
    );
}

#[test]
fn limits_are_set_and_taken_away() {
    let mut throttling = Throttling::default();
    for (key, text) in [("by", "role"), (NODE, "3"), (SHARED, "4")] {
        assert_eq!(throttling.set(key, Some(text)), Ok(()));
    }
    assert_eq!(throttling, limits(Some(By::Role), Some(3), Some(4)));
    assert!(!throttling.is_empty());
    for key in ["by", NODE, SHARED] {
        assert_eq!(throttling.set(key, None), Ok(()));
    }
    assert!(throttling.is_empty());
}

fn limits(by: Option<By>, node_limit: Option<u32>, shared_limit: Option<u32>) -> Throttling {
    Throttling {
        by,
        node_limit,
        shared_limit,
    }
}

const NO_LIMIT: &str = "throttling.node_limit or throttling.shared_limit is required when throttling.by is set; set \
                        throttling as null to disable throttling instead";

#[rstest]
#[case::nothing(limits(None, None, None), None)]
#[case::by_only(limits(Some(By::Role), None, None), Some(NO_LIMIT.to_owned()))]
#[case::zero(limits(None, Some(0), None), Some(zero("0", "unset")))]
#[case::zeros(limits(None, Some(0), Some(0)), Some(zero("0", "0")))]
#[case::shared_zero(limits(None, None, Some(0)), Some(zero("unset", "0")))]
#[case::one(limits(None, Some(1), Some(0)), None)]
#[case::shared(limits(Some(By::Username), Some(0), Some(1)), None)]
fn limits_have_to_let_a_search_through(
    #[case] throttling: Throttling,
    #[case] refusal: Option<String>,
) {
    let checked = throttling.check().err();
    assert_eq!(checked.map(|refused| refused.reason), refusal);
}

fn zero(node: &str, shared: &str) -> String {
    format!(
        "Effective throttle ceiling is 0 (node_limit={node}, shared_limit={shared}); this would reject all requests. \
         Set at least one limit to a positive value, or set throttling as null to disable throttling"
    )
}

#[rstest]
#[case::group(None, "id:group:group", "workload group [g]")]
#[case::user(
    Some(By::Username),
    "id:username:ann",
    "workload group [g] for username [ann]"
)]
#[case::role(Some(By::Role), "id:role:cook", "workload group [g] for role [cook]")]
fn searches_share_a_limit(#[case] by: Option<By>, #[case] key: &str, #[case] described: &str) {
    let roles = ["waiter", "cook"].map(str::to_owned);
    let sharer = limits(by, None, Some(1)).sharer(Some("ann"), &roles);
    let sharer = sharer.expect("a sharer");
    assert_eq!(sharer.key("id"), key);
    assert_eq!(sharer.described("g"), described);
}

#[rstest]
#[case::no_user(limits(Some(By::Username), Some(1), None))]
#[case::no_role(limits(Some(By::Role), Some(1), None))]
#[case::no_limit(limits(None, None, None))]
fn a_search_that_no_limit_is_for_is_not_throttled(#[case] throttling: Throttling) {
    assert_eq!(throttling.sharer(None, &[]), None);
}

/// OpenSearch 3.10.1's words.
#[rstest]
#[case::node(
    Some(1),
    None,
    Breach::Full,
    "reached its per-node limit of 1 concurrent requests."
)]
#[case::both(
    Some(1),
    Some(2),
    Breach::Full,
    "reached its per-node limit of 1 and shared limit of 2 concurrent requests."
)]
#[case::shared(
    Some(0),
    Some(2),
    Breach::Full,
    "reached its shared limit of 2 concurrent requests."
)]
#[case::uncounted(
    None,
    Some(2),
    Breach::Uncounted,
    "could not check its shared limit of 2 concurrent requests (cluster-wide throttle unavailable)."
)]
#[case::full_and_uncounted(
    Some(1),
    Some(2),
    Breach::Uncounted,
    "reached its per-node limit of 1 concurrent requests and could not check its shared limit of 2 concurrent \
     requests (cluster-wide throttle unavailable)."
)]
fn a_refusal_names_the_limits(
    #[case] node: Option<u32>,
    #[case] shared: Option<u32>,
    #[case] breach: Breach,
    #[case] why: &str,
) {
    let refusal = limits(None, node, shared).refusal("workload group [g]", breach);
    assert_eq!(
        refusal,
        format!("Request throttled: workload group [g] {why}")
    );
}
