//! Context ids, limits and keep-alives.

use std::{collections::BTreeMap, time::Duration};

use edgewit_core::error::ErrorKind;
use rstest::rstest;

use super::{
    Context, Contexts, MAX_PITS, MAX_SCROLLS, Scroll, check_keep_alive, pit_id, scroll_id,
};

fn context(scroll: bool, keep_alive: Duration) -> Context {
    let scroll = scroll.then(|| Scroll {
        request: edgewit_core::search::request::SearchRequest::default(),
        after: None,
        sorted: false,
    });
    Context::open(Vec::new(), BTreeMap::new(), keep_alive, scroll)
}

#[test]
fn an_id_names_its_context_and_only_its_kind() {
    let contexts = Contexts::default();
    let scroll = contexts
        .insert(context(true, Duration::from_secs(60)))
        .unwrap();
    let pit = contexts
        .insert(context(false, Duration::from_secs(60)))
        .unwrap();

    assert_eq!(scroll_id(&scroll).unwrap(), 1);
    assert_eq!(pit_id(&pit).unwrap(), 2);
    assert_eq!(
        scroll_id(&pit).unwrap_err().reason,
        "Cannot parse scroll id"
    );
    assert_eq!(
        pit_id(&scroll).unwrap_err().reason,
        format!("invalid id: [{scroll}]")
    );
}

#[rstest]
#[case::garbage("garbage")]
#[case::empty("")]
#[case::not_base64("!!!")]
fn a_malformed_scroll_id_is_refused(#[case] id: &str) {
    let error = scroll_id(id).unwrap_err();

    assert_eq!(error.kind, ErrorKind::IllegalArgumentException);
    assert_eq!(error.reason, "Cannot parse scroll id");
}

#[test]
fn a_context_past_its_keep_alive_is_gone() {
    let contexts = Contexts::default();
    let id = contexts.insert(context(true, Duration::ZERO)).unwrap();

    assert!(contexts.touch(scroll_id(&id).unwrap(), None).is_none());
}

#[test]
fn touching_renews_and_can_change_the_keep_alive() {
    let contexts = Contexts::default();
    let id = contexts
        .insert(context(false, Duration::from_secs(60)))
        .unwrap();
    let number = pit_id(&id).unwrap();

    let touched = contexts
        .touch(number, Some(Duration::from_secs(120)))
        .unwrap();

    assert_eq!(touched.keep_alive, Duration::from_secs(120));
    assert_eq!(contexts.pits()[0].1.keep_alive, Duration::from_secs(120));
}

#[test]
fn removing_frees_a_context_once() {
    let contexts = Contexts::default();
    let id = contexts
        .insert(context(true, Duration::from_secs(60)))
        .unwrap();
    let number = scroll_id(&id).unwrap();

    assert!(contexts.remove(number).is_some());
    assert!(contexts.remove(number).is_none());
}

#[test]
fn remove_all_takes_only_the_kind_asked_for() {
    let contexts = Contexts::default();
    contexts
        .insert(context(true, Duration::from_secs(60)))
        .unwrap();
    let pit = contexts
        .insert(context(false, Duration::from_secs(60)))
        .unwrap();

    assert_eq!(contexts.remove_all(true, None).len(), 1);
    assert_eq!(
        contexts
            .pits()
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        vec![pit]
    );
}

#[test]
fn advance_records_where_a_scroll_stopped() {
    let contexts = Contexts::default();
    let id = contexts
        .insert(context(true, Duration::from_secs(60)))
        .unwrap();
    let number = scroll_id(&id).unwrap();

    contexts.advance(number, Some(vec![serde_json::json!(7)]));

    let scroll = contexts.touch(number, None).unwrap().scroll.unwrap();
    assert_eq!(scroll.after, Some(vec![serde_json::json!(7)]));
}

#[rstest]
#[case::scrolls(
    true,
    MAX_SCROLLS,
    "Trying to create too many scroll contexts. Must be less than or equal to: [500]. This limit can be set by changing the [search.max_open_scroll_context] setting."
)]
#[case::pits(
    false,
    MAX_PITS,
    "Trying to create too many Point In Time contexts. Must be less than or equal to: [300]. This limit can be set by changing the [search.max_open_pit_context] setting."
)]
fn too_many_open_contexts_are_refused(
    #[case] scroll: bool,
    #[case] limit: usize,
    #[case] reason: &str,
) {
    let contexts = Contexts::default();
    for _ in 0..limit {
        contexts
            .insert(context(scroll, Duration::from_secs(60)))
            .unwrap();
    }

    let error = contexts
        .insert(context(scroll, Duration::from_secs(60)))
        .unwrap_err();

    assert_eq!(error.kind, ErrorKind::RejectedExecutionException);
    assert_eq!(error.reason, reason);
    contexts
        .insert(context(!scroll, Duration::from_secs(60)))
        .unwrap();
}

#[rstest]
#[case::a_day(Duration::from_secs(86_400), true)]
#[case::longer(Duration::from_secs(86_401), false)]
fn a_keep_alive_is_at_most_a_day(#[case] keep_alive: Duration, #[case] accepted: bool) {
    let result = check_keep_alive(keep_alive, "2d", "search.max_keep_alive");

    match result {
        Ok(()) => assert!(accepted),
        Err(error) => {
            assert!(!accepted);
            assert_eq!(
                error.reason,
                "Keep alive for request (2d) is too large. It must be less than (1d). This limit can be set by \
                 changing the [search.max_keep_alive] cluster level setting."
            );
        }
    }
}

/// With security on a scroll has an owner, and only the owner may use it; without security there is none.
#[rstest]
#[case::no_owner(None, Some("reader"), true)]
#[case::the_owner(Some("admin"), Some("admin"), true)]
#[case::another_user(Some("admin"), Some("reader"), false)]
#[case::no_user(Some("admin"), None, false)]
fn only_the_owner_may_use_an_owned_context(
    #[case] owner: Option<&str>,
    #[case] user: Option<&str>,
    #[case] allowed: bool,
) {
    let contexts = Contexts::default();
    let mut owned = context(true, Duration::from_secs(60));
    owned.owner = owner.map(str::to_owned);
    let id = scroll_id(&contexts.insert(owned).unwrap()).unwrap();

    assert_eq!(contexts.belongs_to(id, user), allowed);
    assert!(
        contexts.belongs_to(id + 1, user),
        "a missing context is reported as missing, not as another user's"
    );
}

#[test]
fn a_cluster_id_names_its_node_too() {
    let contexts = Contexts::on_node("node-a");
    let scroll = contexts
        .insert(context(true, Duration::from_secs(60)))
        .unwrap();

    assert_eq!(scroll_id(&scroll).unwrap(), 1);
    assert_eq!(super::node_of(&scroll).as_deref(), Some("node-a"));
    let single = Contexts::default()
        .insert(context(true, Duration::from_secs(60)))
        .unwrap();
    assert_eq!(super::node_of(&single), None);
}
