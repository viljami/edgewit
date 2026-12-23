use std::sync::Arc;

use axum::http::StatusCode;
use edgewit_metrics::{Document, document::Measured};
use serde_json::{Value, json};

use super::Batch;
use crate::pressure::Pressure;

fn batch(pressure: &Arc<Pressure>, max: usize) -> Batch {
    Batch::new("metrics".to_owned(), max, pressure.hold())
}

fn gauge(value: f64) -> Document<'static> {
    Document {
        timestamp: "2025-12-23T14:26:40Z",
        name: "load",
        measured: Measured::Gauge { value },
        ..Document::default()
    }
}

#[test]
fn an_id_says_what_the_document_says() {
    let mut batch = batch(&Arc::default(), 10_000);
    for value in [1.0, 2.0, 1.0] {
        batch.add(&gauge(value)).unwrap();
    }
    let (lines, _held) = batch.into_parts();
    let lines: Vec<Value> = lines
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 6);
    assert_eq!(lines[0]["create"]["_index"], "metrics");
    assert_eq!(lines[0]["create"]["_id"].as_str().map(str::len), Some(20));
    assert_eq!(lines[0], lines[4]);
    assert_ne!(lines[0], lines[2]);
    assert_eq!(lines[3]["value"], json!(2.0));
}

#[test]
fn a_batch_has_a_size() {
    let pressure = Arc::default();
    let mut whole = batch(&pressure, usize::MAX);
    whole.add(&gauge(1.0)).unwrap();
    let size = whole.into_parts().0.len();

    assert!(batch(&pressure, size).add(&gauge(1.0)).is_ok());
    let refused = batch(&pressure, size - 1).add(&gauge(1.0)).unwrap_err();
    assert_eq!(refused.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[test]
fn a_batch_counts_as_the_nodes_writes_while_it_is_there() {
    let mut whole = batch(&Arc::default(), usize::MAX);
    whole.add(&gauge(1.0)).unwrap();
    let limit = whole.into_parts().0.len() + 1;
    let pressure = Arc::new(Pressure::new(&format!("{limit}b")));
    let mut first = batch(&pressure, usize::MAX);
    first.add(&gauge(1.0)).unwrap();
    let mut second = batch(&pressure, usize::MAX);
    let refused = second.add(&gauge(1.0)).unwrap_err();
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
    drop(first);
    assert!(second.add(&gauge(1.0)).is_ok());
}
