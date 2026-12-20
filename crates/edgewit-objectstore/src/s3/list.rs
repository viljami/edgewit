//! The answer of S3's `ListObjectsV2`, read from its XML: the objects, the common prefixes and the token of the next
//! page. Only the elements Edgewit needs are read.
//! <https://docs.aws.amazon.com/AmazonS3/latest/API/API_ListObjectsV2.html>

use crate::xml::{element, elements, unescape};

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

#[cfg(test)]
mod tests;
