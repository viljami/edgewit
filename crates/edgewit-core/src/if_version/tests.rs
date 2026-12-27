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

/// What OpenSearch 3.10 says of a write with a version.
#[rstest]
#[case::none(-3, None, &[])]
#[case::no_document(-4, None, &[])]
#[case::counted_here(5, None, &[NOT_INTERNAL])]
#[case::below_one(0, None, &["illegal version value [0] for version type [INTERNAL]", NOT_INTERNAL])]
#[case::external(0, Some("external"), &[])]
#[case::no_external(-3, Some("external"), &["illegal version value [-3] for version type [EXTERNAL]"])]
#[case::external_no_document(-4, Some("external_gte"), &["illegal version value [-4] for version type [EXTERNAL_GTE]"])]
fn a_write_with_a_version_is_checked(
    #[case] version: i64,
    #[case] kind: Option<&str>,
    #[case] failures: &[&str],
) {
    assert_eq!(expecting(version, kind).failures(), failures);
}

/// What a write asks for when another system counts the versions.
fn external(version: i64, kind: &str) -> External {
    let meta = IndexMeta::new("stock").unwrap();
    expecting(version, Some(kind)).external(&meta).unwrap()
}

#[rstest]
#[case::a_new_document("external", 0, None, true)]
#[case::newer("external", 6, Some(5), true)]
#[case::the_same("external", 5, Some(5), false)]
#[case::older("external", 4, Some(5), false)]
#[case::newer_or_the_same("external_gte", 5, Some(5), true)]
#[case::older_than_that("external_gte", 4, Some(5), false)]
fn a_late_write_is_refused(
    #[case] kind: &str,
    #[case] version: i64,
    #[case] previous: Option<u64>,
    #[case] is_taken: bool,
) {
    let after = external(version, kind).after("1", previous);
    assert_eq!(after.is_ok(), is_taken);
    if let Ok(after) = after {
        assert_eq!(Ok(after), u64::try_from(version));
    }
}

#[rstest]
#[case::external(
    "external",
    "[1]: version conflict, current version [5] is higher or equal to the one provided [3]"
)]
#[case::external_gte(
    "external_gte",
    "[1]: version conflict, current version [5] is higher than the one provided [3]"
)]
fn a_conflict_names_both_versions(#[case] kind: &str, #[case] reason: &str) {
    let error = external(3, kind).after("1", Some(5)).unwrap_err();
    assert_eq!(error.kind, ErrorKind::VersionConflictEngineException);
    assert_eq!(error.reason, reason);
}

/// A copy keeps the version of its document only when another system counts them.
#[test]
fn a_copy_keeps_an_external_version() {
    let versions = |kind| {
        let mut versions = IfVersion::default();
        versions.set_type(kind).unwrap();
        versions.of(7).named()
    };
    assert_eq!(versions("internal"), None);
    assert_eq!(versions("external_gt"), Some((7, "external")));
    assert_eq!(versions("external_gte"), Some((7, "external_gte")));
}

#[rstest]
#[case::no_document(expecting(-4, None), true)]
#[case::a_version(expecting(4, None), false)]
#[case::any(IfVersion::default(), false)]
#[case::of_another_system(expecting(-4, Some("external")), false)]
fn minus_four_asks_for_no_document(#[case] version: IfVersion, #[case] is_asked: bool) {
    assert_eq!(version.wants_none(), is_asked);
}
