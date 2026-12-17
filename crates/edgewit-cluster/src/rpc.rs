//! The receiving side of [`crate::network`]: what a node answers to `/_raft/<kind>`.

use std::io::Cursor;

use openraft::{
    Snapshot,
    alias::{LogIdOf, VoteOf},
    errors::RaftError,
    raft::{AppendError, AppendResult, ConflictHint, SnapshotResponse, TransferLeaderResponse},
};
use serde::{Deserialize, Serialize};

use crate::{Raft, TypeConfig};

/// An append's outcome as it travels: openraft's `AppendResult` has no serde form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppendReply {
    Accepted(Option<LogIdOf<TypeConfig>>),
    Conflict {
        log_id: LogIdOf<TypeConfig>,
        hint: Option<Vec<LogIdOf<TypeConfig>>>,
    },
    HigherVote(VoteOf<TypeConfig>),
}

impl From<AppendResult<TypeConfig>> for AppendReply {
    fn from(result: AppendResult<TypeConfig>) -> Self {
        match result {
            Ok(log_id) => Self::Accepted(log_id),
            Err(AppendError::Conflict { log_id, hint }) => Self::Conflict {
                log_id,
                hint: hint.map(|hint| hint.log_ids),
            },
            Err(AppendError::HigherVote(vote)) => Self::HigherVote(vote),
        }
    }
}

impl From<AppendReply> for AppendResult<TypeConfig> {
    fn from(reply: AppendReply) -> Self {
        match reply {
            AppendReply::Accepted(log_id) => Ok(log_id),
            AppendReply::Conflict { log_id, hint } => Err(AppendError::Conflict {
                log_id,
                hint: hint.map(ConflictHint::new),
            }),
            AppendReply::HigherVote(vote) => Err(AppendError::HigherVote(vote)),
        }
    }
}

/// Handles the Raft message `kind` with JSON `body`; the JSON answer, or why the body is not a message.
///
/// # Errors
///
/// An unknown `kind`, or a body that does not parse as that kind's message.
pub async fn handle(raft: &Raft, kind: &str, body: &[u8]) -> Result<Vec<u8>, String> {
    let parse_error = |err: serde_json::Error| format!("bad [{kind}] message: {err}");
    let answer = match kind {
        "append" => {
            let request = serde_json::from_slice(body).map_err(parse_error)?;
            serde_json::to_vec(&raft.append_entries(request).await.map(AppendReply::from))
        }
        "vote" => {
            let request = serde_json::from_slice(body).map_err(parse_error)?;
            serde_json::to_vec(&raft.vote(request).await)
        }
        "pre-vote" => {
            let request = serde_json::from_slice(body).map_err(parse_error)?;
            serde_json::to_vec(&raft.pre_vote(request).await)
        }
        "snapshot" => {
            let (vote, meta, data) = serde_json::from_slice(body).map_err(parse_error)?;
            let snapshot = Snapshot {
                meta,
                snapshot: Cursor::new(data),
            };
            let answer: Result<SnapshotResponse<TypeConfig>, RaftError<TypeConfig>> = raft
                .install_full_snapshot(vote, snapshot)
                .await
                .map_err(RaftError::Fatal);
            serde_json::to_vec(&answer)
        }
        "transfer-leader" => {
            let request = serde_json::from_slice(body).map_err(parse_error)?;
            let answer: Result<TransferLeaderResponse<TypeConfig>, RaftError<TypeConfig>> = raft
                .handle_transfer_leader(request)
                .await
                .map_err(RaftError::Fatal);
            serde_json::to_vec(&answer)
        }
        _ => return Err(format!("no Raft message [{kind}]")),
    };
    answer.map_err(|err| err.to_string())
}
