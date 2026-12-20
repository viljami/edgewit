//! The answer of S3's `ListObjectsV2`, read from its XML: the objects, the common prefixes and the token of the next
//! page. Only the elements Edgewit needs are read.
//! <https://docs.aws.amazon.com/AmazonS3/latest/API/API_ListObjectsV2.html>

/// One page of a listing.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Page {
    /// Each object's key, size and `LastModified` text.
    pub objects: Vec<(String, u64, String)>,
    /// The common prefixes, as S3 gives them (ending in the delimiter).
    pub prefixes: Vec<String>,
    /// The token of the next page, when the listing is truncated.
    pub next: Option<String>,
}

/// Reads a `ListBucketResult`.
#[must_use]
pub fn parse(xml: &str) -> Page {
    let mut page = Page::default();
    for contents in elements(xml, "Contents") {
        let key = element(contents, "Key").map(unescape).unwrap_or_default();
        let size = element(contents, "Size")
            .and_then(|size| size.trim().parse().ok())
            .unwrap_or(0);
        let modified = element(contents, "LastModified")
            .unwrap_or_default()
            .to_owned();
        page.objects.push((key, size, modified));
    }
    for prefixes in elements(xml, "CommonPrefixes") {
        if let Some(prefix) = element(prefixes, "Prefix") {
            page.prefixes.push(unescape(prefix));
        }
    }
    if element(xml, "IsTruncated").is_some_and(|truncated| truncated.trim() == "true") {
        page.next = element(xml, "NextContinuationToken").map(unescape);
    }
    page
}

/// The text of every `<name>` element in `xml`, in order.
fn elements<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    let mut found = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after = &rest[start + open.len()..];
        let Some(end) = after.find(&close) else {
            break;
        };
        found.push(&after[..end]);
        rest = &after[end + close.len()..];
    }
    found
}

/// The text of the first `<name>` element in `xml`.
fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    elements(xml, name).into_iter().next()
}

/// XML's five escapes undone.
fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests;
