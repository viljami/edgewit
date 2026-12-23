use edgewit_core::settings::{IndexSettings, remote_store::RemoteStore};
use rstest::rstest;

use super::*;

/// As OpenSearch 3.10.1 refuses them.
#[rstest]
#[case::unknown(
    r#"{"x": false}"#,
    "Unknown parameter [x]. Only [search_only] is allowed."
)]
#[case::unknown_too(
    r#"{"search_only": true, "y": 1}"#,
    "Unknown parameter [y]. Only [search_only] is allowed."
)]
#[case::empty("{}", "Parameter [search_only] is required")]
#[case::text(
    r#"{"search_only": "x"}"#,
    "Parameter [search_only] must be a boolean (true or false)"
)]
#[case::none("", "Request body must be valid JSON")]
#[case::half("{", "Request body must be valid JSON")]
fn a_bad_body_is_refused(#[case] body: &str, #[case] reason: &str) {
    assert_eq!(search_only(body.as_bytes()).unwrap_err().reason, reason);
}

#[rstest]
fn a_body_says_which(#[values(true, false)] only: bool) {
    let body = json!({ "search_only": only }).to_string();
    assert_eq!(search_only(body.as_bytes()), Ok(only));
}

fn logs() -> IndexMeta {
    IndexMeta {
        settings: IndexSettings {
            remote_store: Some(RemoteStore {
                segments: "s".to_owned(),
                translog: "t".to_owned(),
            }),
            ..IndexSettings::default()
        },
        ..IndexMeta::new("logs").unwrap()
    }
}

/// Whether `meta` is about to be, and is, left only the copies that search.
fn shown(meta: &IndexMeta) -> (bool, bool) {
    let blocks = &meta.settings.blocks;
    (blocks.is_scaling(), blocks.is_search_only())
}

#[test]
fn an_index_goes_through_the_steps() {
    let mut meta = logs();
    Step::Prepare.take(&mut meta, true).unwrap();
    assert_eq!(shown(&meta), (true, false));
    // A node that led it may have stopped half way: it is asked for again.
    Step::Prepare.take(&mut meta, true).unwrap();
    Step::Undo.take(&mut meta, true).unwrap();
    assert_eq!(shown(&meta), (false, false));
    Step::Prepare.take(&mut meta, true).unwrap();
    Step::Prepare.take(&mut meta, false).unwrap();
    assert_eq!(shown(&meta), (false, false));

    Step::Prepare.take(&mut meta, true).unwrap();
    Step::Finish.take(&mut meta, true).unwrap();
    assert_eq!(shown(&meta), (false, true));
    let refused = Step::Prepare.take(&mut meta, true).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::IllegalStateException);
    assert_eq!(
        refused.reason,
        "Index [logs] is already in search-only mode"
    );
    Step::Prepare.take(&mut meta, false).unwrap();
    assert_eq!(shown(&meta), (false, false));
    let refused = Step::Prepare.take(&mut meta, false).unwrap_err();
    assert_eq!(refused.reason, "Index [logs] is not in search-only mode");
}

#[test]
fn an_index_that_is_only_here_is_not_scaled() {
    let mut meta = logs();
    meta.settings.remote_store = None;
    assert_eq!(
        Step::Prepare.take(&mut meta, true).unwrap_err().reason,
        "To scale to zero, index.remote_store.enabled must be enabled for index: logs"
    );
}

#[rstest]
#[case::prepare(Step::Prepare)]
#[case::finish(Step::Finish)]
#[case::undo(Step::Undo)]
fn a_step_has_its_header(#[case] step: Step) {
    let mut headers = HeaderMap::new();
    assert_eq!(Step::of(&headers), None);
    headers.insert(STEP, step.name().parse().unwrap());
    assert_eq!(Step::of(&headers), Some(step));
}
