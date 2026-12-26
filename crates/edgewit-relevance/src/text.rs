//! The checks of what people write: names, descriptions and texts.

/// The most characters of a name, a description and any other text.
pub const NAME: usize = 50;
pub const DESCRIPTION: usize = 250;
pub const TEXT: usize = 2000;

/// Line ends, which end what the check for the characters below looks at.
const LINE_ENDS: [char; 5] = ['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}'];

/// Checks `text`, which has at most `longest` characters.
///
/// # Errors
///
/// Why it cannot be used, in OpenSearch's words.
pub fn check(text: Option<&str>, longest: usize) -> Result<&str, String> {
    let text = text.ok_or("Text cannot be null")?;
    if text.is_empty() {
        return Err("Text cannot be empty".into());
    }
    if text.encode_utf16().count() > longest {
        return Err(format!(
            "Text exceeds maximum length of {longest} characters"
        ));
    }
    if text.contains(['"', '\\', '<', '>']) && !text.contains(LINE_ENDS) {
        return Err(
            "Text contains invalid characters (quotes, backslashes, or HTML tags are not allowed)"
                .into(),
        );
    }
    Ok(text)
}

/// Checks a text of a query set, which is one line.
pub(crate) fn check_value(text: &str) -> Result<(), String> {
    check(Some(text), TEXT)?;
    if text.contains(['\n', '\r']) {
        return Err(
            "Text contains reserved characters (newline is not allowed in QuerySet values)".into(),
        );
    }
    Ok(())
}

/// Checks the name of a field that a query of a query set has besides its text.
pub(crate) fn check_key(key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err("Key cannot be empty".into());
    }
    if key.encode_utf16().count() > NAME {
        return Err(format!("Key exceeds maximum length of {NAME} characters"));
    }
    if key.contains(['\n', '\r']) {
        return Err(
            "Key contains reserved characters (newline is not allowed in QuerySet keys)".into(),
        );
    }
    if key.trim_matches(|char| char <= ' ') != key {
        return Err("Key cannot have leading or trailing whitespace".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
