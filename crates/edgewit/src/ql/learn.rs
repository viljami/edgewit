//! `kmeans`, `ad` and `ml` of PPL (ADR 0484). What rows teach about themselves is learned here; a model that is kept, or
//! asked, goes through the API of the algorithms, with the rights of the caller.

use axum::http::Method;
use edgewit_core::{
    ppl::{
        command::{Action, Command, Learn},
        failed,
        table::Table,
    },
    sql::{Failure, SqlError},
};
use edgewit_learn::{Fault, frame::Frame};
use serde_json::{Value, json};

use super::{Runner, select::off};
use crate::{error::OpenSearchError, internal, security::forbidden, sm_jobs::encode};

/// The permission to learn something about rows from themselves.
const BOTH: &str = "cluster:admin/opensearch/ml/trainAndPredict";

impl Runner<'_> {
    /// `table` after `learn`.
    pub(super) async fn learned(&self, table: Table, learn: &Learn) -> Result<Table, SqlError> {
        match &learn.action {
            Action::Both => self.beside(table, learn).await,
            Action::Train { is_later } => self.trained(table, learn, *is_later).await,
            Action::Predict(id) => {
                let (columns, groups) = table.read_by(learn)?;
                let path = format!("_predict/{}/{}", learn.algorithm.name(), encode(id));
                let mut said = Vec::with_capacity(groups.len());
                for group in &groups {
                    let answer = self.asked(&path, learn, &group.frame).await?;
                    let answer = Frame::read(&answer["prediction_result"]).map_err(failed)?;
                    let has = |name: &str| answer.columns.iter().any(|(known, _)| known == name);
                    if learn.made().iter().any(|made| !has(&made.name)) {
                        let name = learn.algorithm.name();
                        let why = format!("The model [{id}] does not know the algorithm [{name}]");
                        return Err(failed(Fault::argument(why)));
                    }
                    said.push(answer);
                }
                Ok(Table::with_said((columns, groups), learn, said))
            }
        }
    }

    /// The rows with what they teach about themselves.
    async fn beside(&self, table: Table, learn: &Learn) -> Result<Table, SqlError> {
        if let Some(subject) = self.reader.subject()
            && !subject.privileges.allows_cluster(BOTH)
        {
            return Err(self.said(forbidden([BOTH], &subject.user)));
        }
        let counts = &self.held.node.ml.counts;
        let _running = counts.begin();
        let command = Command::Learn(Box::new(learn.clone()));
        let done = off(move || table.step(command, Vec::new())).await;
        counts.count(learn.algorithm.name(), None, "train_predict", done.is_err());
        done
    }

    /// The row that names the model of the rows, or the task that makes it.
    async fn trained(
        &self,
        table: Table,
        learn: &Learn,
        is_later: bool,
    ) -> Result<Table, SqlError> {
        let (_, groups) = table.read_by(learn)?;
        let frame = groups.into_iter().next().map(|group| group.frame);
        let path = format!("_train/{}?async={is_later}", learn.algorithm.name());
        let frame = frame.unwrap_or_default();
        let answer = self.asked(&path, learn, &frame).await?;
        let columns = learn.made();
        let row = columns.iter().map(|column| answer[&column.name].clone());
        let rows = vec![row.collect()];
        Ok(Table::of_groups(columns, rows))
    }

    /// What the API at `path` answers about the rows of `frame`.
    async fn asked(&self, path: &str, learn: &Learn, frame: &Frame) -> Result<Value, SqlError> {
        let node = &self.held.node;
        let sent = async {
            let (api, extensions) =
                internal::as_subject(node, &node.api.get()?, self.reader.shared())?;
            let body = json!({"parameters": learn.given, "input_data": frame.show()});
            let path = format!("/_plugins/_ml/{path}");
            internal::answer_with(api, Method::POST, &path, Some(&body), extensions).await
        };
        let sent = Box::pin(sent).await;
        let (status, answer) = sent.map_err(|failed| self.said(failed.into()))?;
        if status.is_success() {
            return Ok(answer);
        }
        Err((self.wrap)(&Failure::of(status.as_u16(), &answer)))
    }

    /// `error` as the language answers it.
    pub(super) fn said(&self, error: OpenSearchError) -> SqlError {
        (self.wrap)(&Failure::of(error.status().as_u16(), &error.body()))
    }
}
