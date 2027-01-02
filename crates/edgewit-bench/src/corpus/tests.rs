use super::*;

const LINES: [&str; 2] = [
    r#"{"@timestamp": 893964617, "clientip":"40.135.0.0", "request": "GET /a \"b\" HTTP/1.0", "status": 200, "size": 24736}"#,
    r#"{"@timestamp": 893964653, "clientip":"232.0.1.255", "request": "GET /b HTTP/1.0", "status": 304}"#,
];

fn sample(total: u64) -> Sample {
    Sample::new(LINES.iter().map(|line| Ok((*line).to_owned())), total).unwrap()
}

fn parsed(sample: &Sample, n: u64) -> Value {
    serde_json::from_str(&sample.document(n)).unwrap()
}

#[test]
fn grown_documents_keep_the_request_and_change_time_and_address() {
    let sample = sample(1000);
    let first = parsed(&sample, 0);
    assert_eq!(first["@timestamp"], START);
    assert_eq!(first["clientip"], "40.135.0.0");
    assert_eq!(first["request"], "GET /a \"b\" HTTP/1.0");
    assert_eq!(first["status"], 200);
    assert_eq!(first["size"], 24736);
    let later = parsed(&sample, 501);
    assert_eq!(later["@timestamp"], START + SPAN * 501 / 1000);
    assert_eq!(later["clientip"], "232.0.1.249", "255 + pass 250");
    assert_eq!(later["request"], "GET /b HTTP/1.0");
    assert_eq!(later.get("size"), None);
}

#[test]
fn addresses_repeat_after_256_passes_and_ten_terabytes_fit_in_the_time_span() {
    let docs = 75_000_000_000;
    let sample = sample(docs);
    assert_eq!(parsed(&sample, 512)["clientip"], "40.135.0.0");
    assert_eq!(parsed(&sample, docs - 1)["@timestamp"], START + SPAN - 1);
}

#[test]
fn only_http_logs_lines_can_grow() {
    let grow = |lines: &[&str]| Sample::new(lines.iter().map(|line| Ok((*line).to_owned())), 1);
    assert!(grow(&[]).is_err());
    assert!(grow(&["", " "]).is_err());
    assert!(grow(&["{}"]).is_err());
    assert!(grow(&[r#"{"clientip": "::1"}"#]).is_err());
    assert!(grow(&["", LINES[0]]).is_ok());
}

/// The sizes of the batches of three until the source is empty, and the documents in them.
fn batches(mut source: Source) -> (Vec<u64>, Vec<String>) {
    let (mut sizes, mut documents) = (Vec::new(), Vec::new());
    while let Some(batch) = source.next(3).unwrap() {
        sizes.push(batch.len());
        documents.extend(batch.documents(&Target::defaults()[0]).unwrap());
    }
    (sizes, documents)
}

#[test]
fn a_source_hands_out_every_document_once() {
    let grown = Source::Grown {
        sample: Arc::new(sample(7)),
        left: 0..7,
    };
    let (sizes, documents) = batches(grown);
    assert_eq!(sizes, [3, 3, 1]);
    let expected: Vec<String> = (0..7).map(|n| sample(7).document(n)).collect();
    assert_eq!(documents, expected);

    let path = std::env::temp_dir().join(format!("edgewit-bench-corpus-{}", std::process::id()));
    std::fs::write(&path, "1\n2\n\n3\n4\n5\n").unwrap();
    let mut options = Options {
        data: path.to_string_lossy().into_owned(),
        ..Options::default()
    };
    let all = batches(Source::open(&options).unwrap());
    options.docs = Some(4);
    let some = batches(Source::open(&options).unwrap());
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        all,
        (
            vec![3, 2],
            ["1", "2", "3", "4", "5"].map(str::to_owned).to_vec()
        )
    );
    assert_eq!(
        some,
        (vec![3, 1], ["1", "2", "3", "4"].map(str::to_owned).to_vec())
    );
}

#[test]
fn readings_need_no_file() {
    let options = Options {
        readings: Some(5),
        ..Options::default()
    };
    let (sizes, documents) = batches(Source::open(&options).unwrap());
    assert_eq!(sizes, [3, 2]);
    let expected: Vec<String> = (0..5).map(crate::sensors::document).collect();
    assert_eq!(documents, expected);
}
