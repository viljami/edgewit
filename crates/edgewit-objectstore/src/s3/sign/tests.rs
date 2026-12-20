use super::*;

/// The example credentials of AWS's documentation, which sign nothing real.
fn example() -> Credentials {
    Credentials {
        access_key: "AKIAIOSFODNN7EXAMPLE".to_owned(),
        secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_owned(),
        session_token: None,
    }
}

fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn a_get_object_signs_as_the_aws_example() {
    // "Example: GET Object" of the SigV4 header-based authentication page.
    let empty = sha256_hex(b"");
    let headers = headers(&[
        ("host", "examplebucket.s3.amazonaws.com"),
        ("range", "bytes=0-9"),
        ("x-amz-content-sha256", &empty),
        ("x-amz-date", "20130524T000000Z"),
    ]);
    let signed = Signed {
        method: "GET",
        path: "/test.txt",
        query: &[],
        headers: &headers,
        payload_hash: &empty,
        amz_date: "20130524T000000Z",
        region: "us-east-1",
    };
    assert_eq!(
        authorization(&example(), &signed),
        "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, \
         SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, \
         Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
    );
}

#[test]
fn a_list_signs_as_the_aws_example() {
    // "Example: GET Bucket (List Objects)".
    let empty = sha256_hex(b"");
    let headers = headers(&[
        ("host", "examplebucket.s3.amazonaws.com"),
        ("x-amz-content-sha256", &empty),
        ("x-amz-date", "20130524T000000Z"),
    ]);
    let query = [
        ("max-keys".to_owned(), "2".to_owned()),
        ("prefix".to_owned(), "J".to_owned()),
    ];
    let signed = Signed {
        method: "GET",
        path: "/",
        query: &query,
        headers: &headers,
        payload_hash: &empty,
        amz_date: "20130524T000000Z",
        region: "us-east-1",
    };
    assert!(
        authorization(&example(), &signed).ends_with(
            "Signature=34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"
        )
    );
}

#[test]
fn encoding_keeps_only_unreserved_bytes() {
    assert_eq!(encode("a b/c~d*", true), "a%20b%2Fc~d%2A");
    assert_eq!(encode("a b/c", false), "a%20b/c");
}

#[test]
fn the_secret_is_never_shown() {
    assert!(!format!("{:?}", example()).contains("EXAMPLEKEY"));
}
