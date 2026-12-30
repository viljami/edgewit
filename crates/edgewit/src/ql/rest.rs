//! `rest` of PPL (ADR 0485): the answer of an API as a row, with the rights of the caller.

use axum::http::Method;
use edgewit_core::{
    ppl::{command::Rest, table::Table},
    sql::{Failure, SqlError},
};
use serde_json::Value;

use super::Runner;
use crate::internal;

impl Runner<'_> {
    /// The health of the cluster.
    pub(super) async fn health(&self, rest: &Rest) -> Result<Table, SqlError> {
        let node = &self.held.node;
        let sent = async {
            let (api, extensions) =
                internal::as_subject(node, &node.api.get()?, self.reader.shared())?;
            let path = format!("/_cluster/health?local={}", rest.is_local);
            internal::exchange(api, Method::GET, &path, None, extensions).await
        };
        let sent = Box::pin(sent).await;
        let (status, body) = sent.map_err(|failed| self.said(failed.into()))?;
        if !status.is_success() {
            let answer = serde_json::from_slice(&body).unwrap_or(Value::Null);
            return Err((self.wrap)(&Failure::of(status.as_u16(), &answer)));
        }
        let mut rows = vec![vec![Value::from(String::from_utf8_lossy(&body))]];
        if rest.most == Some(0) {
            rows.clear();
        }
        Ok(Table::of_groups(vec![Rest::column()], rows))
    }
}
