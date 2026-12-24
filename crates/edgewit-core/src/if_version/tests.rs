use rstest::rstest;

use super::*;
use crate::error::ErrorKind;

fn expecting(version: i64, kind: Option<&str>) -> IfVersion {
    let mut expected = IfVersion::default();
    expected.set_version(version);
    if let Some(kind) = kind {
        expected.set_type(kind).unwrap();
    }
    expected
}

/// What OpenSearch 3.10 reads and refuses.
#[rstest]
#[case::a_version(1, None, None)]
#[case::zero(0, None, Some("illegal version value [0] for version type [INTERNAL]"))]
#[case::below_zero(-1, None, Some("illegal version value [-1] for version type [INTERNAL]"))]
#[case::any(-3, None, None)]
#[case::internal(
    0,
    Some("internal"),
    Some("illegal version value [0] for version type [INTERNAL]")
)]
#[case::external_zero(0, Some("external"), None)]
#[case::external(-1, Some("external"), Some("illegal version value [-1] for version type [EXTERNAL]"))]
#[case::external_gt(-1, Some("external_gt"), Some("illegal version value [-1] for version type [EXTERNAL]"))]
#[case::external_gte(-1, Some("external_gte"), Some("illegal version value [-1] for version type [EXTERNAL_GTE]"))]
fn a_version_no_document_has_is_refused(
    #[case] version: i64,
    #[case] kind: Option<&str>,
    #[case] failure: Option<&str>,
) {
    let reason = failure.map(|failure| format!("Validation Failed: 1: {failure};"));
    let refused = expecting(version, kind).validate().err();
    assert_eq!(refused.map(|error| error.reason), reason);
}

#[test]
fn an_unknown_type_is_refused() {
    let refused = IfVersion::default().set_type("newest").unwrap_err();
    assert_eq!(refused.reason, "No version type match [newest]");
}

#[rstest]
#[case::the_same(expecting(4, None), true)]
#[case::older(expecting(3, None), false)]
#[case::newer(expecting(5, Some("external")), false)]
#[case::any(expecting(-3, None), true)]
#[case::none(IfVersion::default(), true)]
#[case::below_zero(expecting(-1, None), false)]
fn only_the_version_expected_is_read(#[case] expected: IfVersion, #[case] read: bool) {
    let meta = IndexMeta::new("logs").unwrap();
    let checked = expected.check(&meta, "7", 4);
    assert_eq!(checked.is_ok(), read);
    if let Err(conflict) = checked {
        assert_eq!(conflict.kind, ErrorKind::VersionConflictEngineException);
        assert!(
            conflict
                .reason
                .starts_with("[7]: version conflict, current version [4]")
        );
    }
}
