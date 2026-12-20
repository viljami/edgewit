//! Snapshot repositories in object stores (ADR 0069). [`Remote`] opens the repository types other than `fs`.

use std::sync::Arc;

use edgewit_core::{
    error::IndexError,
    snapshot::{Repository, store::Store},
};

pub mod azure;
pub mod http;
pub mod s3;
mod xml;

/// Opens `s3` and `azure` repositories, signing with the credentials it was given.
#[derive(Debug, Clone, Default)]
pub struct Remote {
    s3: Option<s3::Credentials>,
    azure: Option<azure::Credentials>,
}

impl Remote {
    /// Signs with the standard variables: `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and, for temporary
    /// credentials, `AWS_SESSION_TOKEN` for `s3`; `AZURE_STORAGE_ACCOUNT` and `AZURE_STORAGE_KEY` for `azure`.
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
        let azure = var("AZURE_STORAGE_ACCOUNT")
            .zip(var("AZURE_STORAGE_KEY"))
            .map(|(account, key)| azure::Credentials { account, key });
        Self { s3, azure }
    }

    /// Signs `s3` requests with `credentials`.
    #[must_use]
    pub fn with_s3(self, credentials: s3::Credentials) -> Self {
        Self {
            s3: Some(credentials),
            ..self
        }
    }

    /// Signs `azure` requests with `credentials`.
    #[must_use]
    pub fn with_azure(self, credentials: azure::Credentials) -> Self {
        Self {
            azure: Some(credentials),
            ..self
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
            "azure" => Some(
                azure::AzureStore::open(name, repository, self.azure.clone())
                    .map(|store| Arc::new(store) as Arc<dyn Store>),
            ),
            _ => None,
        }
    }
}
