//! Who a request runs as, sent from the coordinating node of a cluster to the nodes that hold its shards (ADR 0040,
//! cluster section): the user and the roles mapped to it, as OpenSearch carries the user in the thread context. The
//! node rebuilds the user's privileges from them with its own copy of the security configuration (the same files on
//! every node), so its searches and gets apply the user's document- and field-level security and field masking.
//!
//! It travels only over the transport, where nodes authenticate each other with mutual TLS: a client cannot send it.

use std::{collections::BTreeSet, sync::Arc};

use axum::{
    extract::Request,
    http::{Extensions, HeaderMap, HeaderName, HeaderValue},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_security::{Subject, user::User};
use serde::{Deserialize, Serialize};

use super::{Caller, Layer, restrictions::Reader};
use crate::{cluster::Cluster, error::OpenSearchError};

/// The transport header of a forwarded request whose user is restricted.
pub const HEADER: HeaderName = HeaderName::from_static("x-edgewit-identity");

/// The transport path a restricted user's forwarded request is sent to, followed by its own path. A node too old to
/// know it answers 404, so the request fails rather than run without the user's restrictions.
pub const FORWARD_AS: &str = "/_cluster_internal/forward_as";

/// A user and its roles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub user: User,
    pub roles: BTreeSet<String>,
}

impl Identity {
    /// The identity of `subject`.
    #[must_use]
    pub fn of(subject: &Subject) -> Self {
        Self {
            user: subject.user.clone(),
            roles: subject.roles().clone(),
        }
    }

    /// The identity of `reader`'s user, when its roles restrict documents or fields: only then does another node
    /// need it.
    #[must_use]
    pub fn restricted(reader: &Reader) -> Option<Self> {
        reader
            .subject()
            .filter(|_| reader.restricts())
            .map(Self::of)
    }

    /// The subject a node rebuilds with `layer`'s configuration.
    #[must_use]
    pub fn subject(self, layer: &Layer) -> Arc<Subject> {
        Arc::new(layer.security.subject_of(self.user, self.roles))
    }

    /// The identity as the [`HEADER`] value: its JSON in base64.
    #[must_use]
    pub fn header(&self) -> Option<HeaderValue> {
        let json = serde_json::to_vec(self).ok()?;
        HeaderValue::from_str(&STANDARD.encode(json)).ok()
    }

    /// The identity a forwarded request's headers carry, if any; `None` inside when the header is there but
    /// unreadable.
    #[must_use]
    pub fn from_headers(headers: &HeaderMap) -> Option<Option<Self>> {
        let Some(value) = headers.get(HEADER) else {
            return Some(None);
        };
        let bytes = STANDARD.decode(value.as_bytes()).ok()?;
        serde_json::from_slice(&bytes).ok().map(Some)
    }
}

/// Where a request for `path` forwarded to another node goes: `forward`, or [`FORWARD_AS`] when its caller's roles
/// restrict documents or fields, when it writes a forwarding rule, a monitor, a transform, a detector or a workflow, which keep
/// their user (ADR 0129, 0195, 0321, 0346, 0423, 0430), when it trains a model with the vectors that the user may read
/// (ADR 0442), when it is a `_reindex`, whose pipelines move documents only where the user may write (ADR 0157), or when it is a
/// search, a deletion of a point in time or a run of an agent, whose node checks the user's permissions on its indices
/// (ADR 0243, 0351). The second adds the caller's identity to `headers`.
///
/// # Errors
///
/// The identity cannot be written.
pub fn outgoing<'a>(
    forward: &'a str,
    path: &str,
    extensions: &Extensions,
    headers: &mut HeaderMap,
) -> Result<&'a str, OpenSearchError> {
    let caller = extensions.get::<Caller>();
    let keeps_user = [
        crate::forward::PATH,
        crate::alerting::PATH,
        crate::security_analytics::PATH,
        crate::transforms::PATH,
        crate::detectors::PATH,
        crate::detectors::FORECAST_PATH,
        crate::vector_models::PATH,
        crate::flow::PATH,
    ]
    .iter()
    .any(|start| path.starts_with(start));
    let identity = if keeps_user
        || crate::ml::agents::is_run(path)
        || path == "/_reindex"
        || path == "/_search"
        || path == crate::search::pit::PATH
    {
        caller.map(|caller| Identity::of(&caller.0))
    } else {
        Identity::restricted(&Reader::new(caller))
    };
    let Some(identity) = identity else {
        return Ok(forward);
    };
    let value = identity
        .header()
        .ok_or_else(|| OpenSearchError::security("the user cannot be sent to another node"))?;
    headers.insert(HEADER, value);
    Ok(FORWARD_AS)
}

/// Puts the caller a forwarded request's [`HEADER`] names on it, rebuilt with this node's security configuration.
///
/// # Errors
///
/// A header that cannot be read, or security that is not ready on this node: the request is not run unrestricted.
pub fn incoming(cluster: &Cluster, request: &mut Request) -> Result<(), OpenSearchError> {
    let identity = Identity::from_headers(request.headers()).ok_or_else(|| {
        OpenSearchError::security("the identity of a forwarded request cannot be read")
    })?;
    let Some(identity) = identity else {
        return Ok(());
    };
    let Some(layer) = cluster.security.get() else {
        return Err(OpenSearchError::security(
            "security is not ready on this node for a forwarded request",
        ));
    };
    request
        .extensions_mut()
        .insert(Caller(identity.subject(layer)));
    Ok(())
}

#[cfg(test)]
mod tests;
