//! Errors as OpenSearch's exceptions tell of themselves in Java: with the names of their classes and with every cause,
//! which `_validate/query` shows (ADR 0283).

use super::{ErrorKind, IndexError};

/// How many causes Java follows before it stops.
const DEEPEST: usize = 12;

impl IndexError {
    /// The error with all its causes, as OpenSearch's `getDetailedMessage` gives it: `ParsingException[Failed to
    /// parse]; nested: NumberFormatException[For input string: "x"];; java.lang.NumberFormatException: For input
    /// string: "x"`.
    #[must_use]
    pub fn detailed(&self) -> String {
        let Some(cause) = self.cause() else {
            return named(self);
        };
        let chain = std::iter::successors(Some(self), |error| error.cause()).take(DEEPEST);
        let chain: Vec<String> = chain.map(named).collect();
        let cause = cause.told().unwrap_or_else(|| cause.detailed());
        format!("{};; {cause}", chain.join("; nested: "))
    }

    /// What Java prints of an exception that is not one of OpenSearch's own: `java.lang.IllegalArgumentException: no`.
    #[must_use]
    pub fn told(&self) -> Option<String> {
        let name = format!("{}{}", package(self.kind)?, class(self.kind));
        Some(if self.reason.is_empty() {
            name
        } else {
            format!("{name}: {}", self.reason)
        })
    }

    /// The first of its causes, which OpenSearch calls the root one: the error itself if nothing caused it.
    #[must_use]
    pub fn root(&self) -> &Self {
        let causes = std::iter::successors(Some(self), |error| error.cause());
        causes.take(DEEPEST).last().unwrap_or(self)
    }

    /// The error that this one was caused by.
    fn cause(&self) -> Option<&Self> {
        let detail = self.detail.as_deref()?;
        detail.caused_by.as_ref().or(detail.cause.as_ref())
    }
}

/// An error by its class and reason, as in `ParsingException[Failed to parse]`.
fn named(error: &IndexError) -> String {
    let class = class(error.kind);
    if error.reason.is_empty() {
        return class;
    }
    format!("{class}[{}]", error.reason)
}

/// The name of an error's class: `query_shard_exception` is `QueryShardException`.
fn class(kind: ErrorKind) -> String {
    match kind {
        // OpenSearch leaves out its own name in an error's type.
        ErrorKind::ParseException
        | ErrorKind::Exception
        | ErrorKind::RefusedException
        | ErrorKind::RejectedExecutionException
        | ErrorKind::SecurityException
        | ErrorKind::StatusException
        | ErrorKind::RefusedStatusException
        | ErrorKind::RemoteStatusException(_) => format!("OpenSearch{}", java_name(kind.as_str())),
        _ => java_name(kind.as_str()),
    }
}

/// OpenSearch's Java name of an error type: `query_shard_exception` is `QueryShardException`.
#[must_use]
pub fn java_name(kind: &str) -> String {
    kind.split('_')
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .collect()
}

/// Whether an error is one of OpenSearch's own exceptions, which it looks for as the root cause of the others.
#[must_use]
pub const fn is_of_opensearch(kind: ErrorKind) -> bool {
    package(kind).is_none()
}

/// What goes before the class of an exception that is not one of OpenSearch's own when it tells of itself.
const fn package(kind: ErrorKind) -> Option<&'static str> {
    Some(match kind {
        ErrorKind::ArithmeticException
        | ErrorKind::ArrayIndexOutOfBoundsException
        | ErrorKind::ClassCastException
        | ErrorKind::ClassNotFoundException
        | ErrorKind::IllegalArgumentException
        | ErrorKind::IllegalStateException
        | ErrorKind::IndexOutOfBoundsException
        | ErrorKind::NullPointerException
        | ErrorKind::NumberFormatException
        | ErrorKind::RuntimeException
        | ErrorKind::Thrown(_)
        | ErrorKind::UnsupportedOperationException => "java.lang.",
        ErrorKind::IoException => "java.io.",
        ErrorKind::NoSuchFileException => "java.nio.file.",
        ErrorKind::SyntaxException => "org.apache.lucene.queryparser.classic.",
        ErrorKind::DateTimeException => "java.time.",
        ErrorKind::DateTimeParseException => "java.time.format.",
        ErrorKind::ZoneRulesException => "java.time.zone.",
        ErrorKind::NamedObjectNotFoundException | ErrorKind::XContentParseException => {
            "org.opensearch.core.xcontent."
        }
        ErrorKind::QueryValidationException => "org.opensearch.index.query.",
        ErrorKind::InvalidShapeException => "org.locationtech.spatial4j.exception.",
        ErrorKind::TooManyClauses | ErrorKind::TooManyNestedClauses => {
            "org.apache.lucene.search.IndexSearcher$"
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
