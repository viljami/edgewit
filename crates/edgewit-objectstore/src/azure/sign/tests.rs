use super::*;

fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn the_string_to_sign_follows_the_documented_layout() {
    // The List Blobs example of the Shared Key page: `/myaccount/mycontainer` and its sorted, lower-cased query.
    let headers = headers(&[
        ("x-ms-version", "2021-08-06"),
        ("x-ms-date", "Sat, 21 Feb 2015 00:48:38 GMT"),
        ("content-length", "0"),
    ]);
    let query = [
        ("restype".to_owned(), "container".to_owned()),
        ("comp".to_owned(), "list".to_owned()),
        ("include".to_owned(), "snapshots".to_owned()),
        ("include".to_owned(), "metadata".to_owned()),
    ];
    let signed = Signed {
        method: "GET",
        path: "/mycontainer",
        query: &query,
        headers: &headers,
    };
    assert_eq!(
        string_to_sign("myaccount", &signed),
        "GET\n\n\n\n\n\n\n\n\n\n\n\n\
         x-ms-date:Sat, 21 Feb 2015 00:48:38 GMT\nx-ms-version:2021-08-06\n\
         /myaccount/mycontainer\ncomp:list\ninclude:metadata,snapshots\nrestype:container"
    );
}

#[test]
fn a_put_signs_its_length_and_type() {
    let headers = headers(&[
        ("content-length", "11"),
        ("content-type", "application/octet-stream"),
        ("x-ms-blob-type", "BlockBlob"),
    ]);
    let signed = Signed {
        method: "PUT",
        path: "/c/a%20b",
        query: &[],
        headers: &headers,
    };
    assert_eq!(
        string_to_sign("acct", &signed),
        "PUT\n\n\n11\n\napplication/octet-stream\n\n\n\n\n\n\nx-ms-blob-type:BlockBlob\n/acct/c/a%20b"
    );
}

#[test]
fn the_signature_is_the_base64_hmac_of_the_string_with_the_decoded_key() {
    // `test-key`, base64.
    let credentials = Credentials {
        account: "devstoreaccount1".to_owned(),
        key: "dGVzdC1rZXk=".to_owned(),
    };
    let signed = Signed {
        method: "GET",
        path: "/c/b",
        query: &[],
        headers: &[],
    };
    let key = BASE64.decode(&credentials.key).unwrap();
    let expected = BASE64.encode(
        hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, &key),
            string_to_sign("devstoreaccount1", &signed).as_bytes(),
        )
        .as_ref(),
    );
    assert_eq!(
        authorization(&credentials, &signed).unwrap(),
        format!("SharedKey devstoreaccount1:{expected}")
    );
    let bad = Credentials {
        key: "not base64!".to_owned(),
        ..credentials
    };
    assert_eq!(
        authorization(&bad, &signed).unwrap_err(),
        "the storage account key is not base64"
    );
    assert!(!format!("{bad:?}").contains("base64"));
}
