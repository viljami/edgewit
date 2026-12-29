//! What the cluster settings say about notifications (ADR 0448).

use std::{
    sync::{Arc, PoisonError, RwLock},
    time::Duration,
};

use edgewit_notifications::config::KINDS;

use super::connect::Denied;

/// The types of configurations that are offered.
pub const KINDS_OFFERED: &str = "opensearch.notifications.core.allowed_config_types";
/// OpenSearch's default: all it has.
pub const DEFAULT_KINDS: &str = r#"["slack", "chime", "microsoft_teams", "webhook", "email", "sns", "ses_account",
"smtp_account", "email_group"]"#;
/// Whether explanations may be offered.
pub const TOOLTIPS: &str = "opensearch.notifications.core.tooltip_support";
/// The hosts and networks that no channel reaches, next to those of the configuration.
pub const DENIED: &str = "opensearch.notifications.core.http.host_deny_list";
/// How many milliseconds a server has to take a connection.
pub const CONNECTION: &str = "opensearch.notifications.core.http.connection_timeout";
/// How many milliseconds a server has to answer.
pub const ANSWER: &str = "opensearch.notifications.core.http.socket_timeout";
/// How long a mail may be.
pub const MAIL: &str = "opensearch.notifications.core.email.size_limit";
/// What the headers of a mail count, however long they are.
pub const HEADERS: &str = "opensearch.notifications.core.email.minimum_header_length";

/// The longest title and text of a message that a request brings, and whether it may bring more than text.
pub const TITLE: &str = "opensearch.notifications.send_api.max_title_length";
pub const TEXT: &str = "opensearch.notifications.send_api.max_text_length";
pub const HTML: &str = "opensearch.notifications.send_api.allow_html_and_attachments";

/// The values of the settings.
#[derive(Debug)]
pub struct Limits {
    pub kinds: Vec<String>,
    pub has_tooltips: bool,
    pub denied: Vec<Denied>,
    pub connection: Duration,
    pub answer: Duration,
    pub mail: i64,
    pub headers: i64,
    pub title: usize,
    pub text: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            kinds: KINDS.iter().map(|kind| (*kind).to_owned()).collect(),
            has_tooltips: true,
            denied: Vec::new(),
            connection: Duration::from_secs(5),
            answer: Duration::from_secs(50),
            mail: 10_000_000,
            headers: 160,
            title: 99,
            text: 16_384,
        }
    }
}

/// Those of this node, as `PUT _cluster/settings` last set them.
static NODE: RwLock<Option<Arc<Limits>>> = RwLock::new(None);

/// Sets this node's from the values of the settings: texts with `value`, lists with `words`.
pub fn set(value: impl Fn(&str) -> String, words: impl Fn(&str) -> Vec<String>) {
    let limits = Limits::of(value, words);
    *NODE.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(limits));
}

/// This node's.
#[must_use]
pub fn get() -> Arc<Limits> {
    let set = NODE.read().unwrap_or_else(PoisonError::into_inner).clone();
    set.unwrap_or_default()
}

impl Limits {
    fn of(value: impl Fn(&str) -> String, words: impl Fn(&str) -> Vec<String>) -> Self {
        let default = Self::default();
        let millis = |name, default| {
            let millis = value(name).parse::<u64>();
            // No server answers at once: as in OpenSearch, 0 sets no limit, and Edgewit keeps its own.
            millis.map_or(default, |millis| match millis {
                0 => default,
                millis => Duration::from_millis(millis),
            })
        };
        Self {
            // Edgewit offers none that it does not have.
            kinds: words(KINDS_OFFERED)
                .into_iter()
                .filter(|kind| KINDS.contains(&kind.as_str()))
                .collect(),
            has_tooltips: value(TOOLTIPS) != "false",
            denied: words(DENIED)
                .iter()
                .map(|entry| Denied::of(entry))
                .collect(),
            connection: millis(CONNECTION, default.connection),
            answer: millis(ANSWER, default.answer),
            mail: value(MAIL).parse().unwrap_or(default.mail),
            headers: value(HEADERS).parse().unwrap_or(default.headers),
            title: value(TITLE).parse().unwrap_or(default.title),
            text: value(TEXT).parse().unwrap_or(default.text),
        }
    }

    /// Whether a mail with this `title` and `text` is longer than the settings allow, as OpenSearch guesses its length.
    #[must_use]
    pub fn is_too_long(&self, title: &str, text: &str) -> bool {
        let units = |text: &str| i64::try_from(text.encode_utf16().count()).unwrap_or(i64::MAX);
        let length = self
            .headers
            .saturating_add(units(title))
            .saturating_add(units(text));
        length > self.mail
    }
}

#[cfg(test)]
mod tests;
