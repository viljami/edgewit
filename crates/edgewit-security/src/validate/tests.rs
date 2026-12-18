//! What a security configuration may not contain.

use rstest::rstest;

use super::{role, user};
use crate::{
    fixtures::HASH,
    model::{IndexPermission, InternalUser, Role},
};

#[rstest]
#[case::dls(IndexPermission { dls: Some("{\"match_all\":{}}".to_owned()), ..IndexPermission::default() }, "dls")]
#[case::fls(IndexPermission { fls: vec!["~secret".to_owned()], ..IndexPermission::default() }, "fls")]
#[case::masking(IndexPermission { masked_fields: vec!["ssn".to_owned()], ..IndexPermission::default() }, "masked_fields")]
fn document_and_field_level_security_are_refused(
    #[case] grant: IndexPermission,
    #[case] field: &str,
) {
    let err = role(&Role {
        index_permissions: vec![grant],
        ..Role::default()
    })
    .expect_err("refused");

    assert!(err.starts_with(field), "{err}");
    assert!(err.contains("not supported by Edgewit"), "{err}");
}

#[test]
fn an_empty_dls_is_no_dls() {
    let grant = IndexPermission {
        dls: Some(String::new()),
        ..IndexPermission::default()
    };

    assert_eq!(
        role(&Role {
            index_permissions: vec![grant],
            ..Role::default()
        }),
        Ok(())
    );
}

#[rstest]
#[case::missing("", "hash is missing")]
#[case::not_bcrypt("plain", "hash is not a bcrypt hash")]
fn a_user_needs_a_bcrypt_hash(#[case] hash: &str, #[case] message: &str) {
    let err = user(&InternalUser {
        hash: hash.to_owned(),
        ..InternalUser::default()
    })
    .expect_err("refused");

    assert!(err.starts_with(message), "{err}");
}

#[test]
fn a_user_with_a_bcrypt_hash_is_fine() {
    assert_eq!(
        user(&InternalUser {
            hash: HASH.to_owned(),
            ..InternalUser::default()
        }),
        Ok(())
    );
}
