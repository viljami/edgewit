//! Snapshot repositories in object stores (ADR 0069). [`Remote`] opens the repository types other than `fs`.

use std::sync::Arc;

use edgewit_core::{
    error::IndexError,
    snapshot::{Repository, store::Store},
};

pub mod http;
pub mod s3;

/// Opens `s3` repositories, signing with the credentials it was given.
#[derive(Debug, Clone, Default)]
pub struct Remote {
    s3: Option<s3::Credentials>,
}

impl Remote {
    /// Signs with the standard AWS variables: `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and, for temporary
    /// credentials, `AWS_SESSION_TOKEN`.
    #[must_use]
    pub fn from_env() -> Self {
        let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        let s3 = var("AWS_ACCESS_KEY_ID")
            .zip(var("AWS_SECRET_ACCESS_KEY"))
            .map(|(access_key, secret_key)| s3::Credentials {
                access_key,
                secret_key,
                session_token: var("AWS_SESSION_TOKEN"),
            });
        Self { s3 }
    }

    /// Signs `s3` requests with `credentials`.
    #[must_use]
    pub fn with_s3(credentials: s3::Credentials) -> Self {
        Self {
            s3: Some(credentials),
        }
    }
}

impl edgewit_core::snapshot::Remote for Remote {
    fn open(
        &self,
        name: &str,
        repository: &Repository,
    ) -> Option<Result<Arc<dyn Store>, IndexError>> {
        match repository.kind.as_str() {
            "s3" => Some(
                s3::S3Store::open(name, repository, self.s3.clone())
                    .map(|store| Arc::new(store) as Arc<dyn Store>),
            ),
            _ => None,
        }
    }
}
