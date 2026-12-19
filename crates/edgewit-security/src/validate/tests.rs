//! What a security configuration may not contain.

use rstest::rstest;

use super::{role, user};
use crate::{
    fixtures::HASH,
    model::{IndexPermission, InternalUser, Role},
};

#[rstest]
#[case::dls_not_json(IndexPermission { dls: Some("owner: kirk".to_owned()), ..IndexPermission::default() }, "dls (document-level security) is not a JSON object: owner: kirk")]
#[case::dls_not_object(IndexPermission { dls: Some("[1]".to_owned()), ..IndexPermission::default() }, "dls (document-level security) is not a JSON object: [1]")]
#[case::fls_mixed(IndexPermission { fls: vec!["title".to_owned(), "~ssn".to_owned()], ..IndexPermission::default() }, "fls (field-level security) mixes fields to show and fields to hide (~); use one or the other")]
#[case::fls_empty(IndexPermission { fls: vec!["~".to_owned()], ..IndexPermission::default() }, "fls (field-level security) has an empty field name")]
#[case::masking(IndexPermission { masked_fields: vec!["ssn".to_owned()], ..IndexPermission::default() }, "masked_fields (field masking) is not supported by Edgewit; remove it, or the role would show what it is meant to hide")]
fn refused_grants(#[case] grant: IndexPermission, #[case] message: &str) {
    let err = role(&Role {
        index_permissions: vec![grant],
        ..Role::default()
    })
    .expect_err("refused");

    assert_eq!(err, message);
}

#[rstest]
#[case::dls(IndexPermission { dls: Some(r#"{"term": {"owner": "${user.name}"}}"#.to_owned()), ..IndexPermission::default() })]
#[case::fls_shown(IndexPermission { fls: vec!["title".to_owned(), "user.*".to_owned()], ..IndexPermission::default() })]
#[case::fls_hidden(IndexPermission { fls: vec!["~ssn".to_owned(), "~salary".to_owned()], ..IndexPermission::default() })]
fn document_and_field_level_security_are_accepted(#[case] grant: IndexPermission) {
    assert_eq!(
        role(&Role {
            index_permissions: vec![grant],
            ..Role::default()
        }),
        Ok(())
    );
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
