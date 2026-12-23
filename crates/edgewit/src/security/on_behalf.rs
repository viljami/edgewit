//! Permissions of a user whose request is not here: one of another cluster (ADR 0086), or one who left a job behind
//! (ADR 0129). Its roles are looked up anew each time.

use std::collections::BTreeMap;

use edgewit_security::{Subject, action::Required, user::User};

use super::{Layer, restrictions};
use crate::{cluster::ccs::RemoteUser, error::OpenSearchError};

/// Checks that the roles of `user` allow `action` on `index` without document- or field-level restrictions. `what`
/// names the request in the refusal.
///
/// # Errors
///
/// 403 for missing permissions, or for restrictions.
pub(crate) fn check(
    layer: &Layer,
    user: &RemoteUser,
    action: &'static str,
    index: &str,
    what: &str,
) -> Result<(), OpenSearchError> {
    let user = User {
        name: user.name.clone(),
        backend_roles: user.backend_roles.clone(),
        attributes: BTreeMap::new(),
        security_roles: Vec::new(),
    };
    let subject = allowed(layer, user, action, index)?;
    if subject.privileges.restricts() {
        return Err(restrictions::unsupported(what, None));
    }
    Ok(())
}

/// The `user` with the roles it has now, which have to allow `action` on `index`.
///
/// # Errors
///
/// 403 for missing permissions.
pub(crate) fn allowed(
    layer: &Layer,
    user: User,
    action: &'static str,
    index: &str,
) -> Result<Subject, OpenSearchError> {
    let subject = layer.security.subject(&layer.security.config(), user, None);
    let required = Required {
        indices: vec![(action, index.to_owned())],
        ..Required::default()
    };
    layer.check(&subject, &required)?;
    Ok(subject)
}
