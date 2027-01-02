//! The settings that OpenSearch gives an index and refuses from a client.

/// Whether `key` is one of these settings.
pub(super) fn is_known(key: &str) -> bool {
    [
        "index.uuid",
        super::tiering::STATE,
        "index.history.uuid",
        "index.verified_before_close",
    ]
    .contains(&key)
}

/// OpenSearch's words for the setting `key` in a request.
pub fn refusal(key: &str) -> String {
    format!("private index setting [{key}] can not be set explicitly")
}
