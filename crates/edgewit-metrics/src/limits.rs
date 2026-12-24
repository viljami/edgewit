//! What one request may hold. An empty message takes two bytes in protobuf and a hundred times that once it is read, so what is
//! read at once has limits.

/// The most bytes of what is read at once: a data point, or what a resource, a scope, a metric or a series says besides
/// the lists below it. As a point it is a histogram with some 15,000 buckets.
pub(crate) const MESSAGE: usize = 256 * 1024;

/// What [`message`] calls a data point.
pub(crate) const POINT: &str = "a data point";

/// The most messages in one list. More data points would not fit the `_bulk` they become.
pub(crate) const LIST: usize = 1_000_000;

/// Refuses a `what` of `bytes` that is too large.
pub(crate) fn message(what: &str, bytes: usize) -> Result<(), String> {
    if bytes > MESSAGE {
        return Err(format!("{what} takes more than {MESSAGE} bytes"));
    }
    Ok(())
}

/// Refuses a list of `length` that is too long.
pub(crate) fn list(length: usize) -> Result<(), String> {
    if length > LIST {
        return Err(format!(
            "a list has more than {LIST} entries; send them in several requests"
        ));
    }
    Ok(())
}
