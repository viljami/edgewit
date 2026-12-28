//! Rows of log lines, and rows that name one another.

use serde_json::{Value, json};

const LINES: [Option<&str>; 12] = [
    Some("Verification succeeded for blk_-1547954353065580372"),
    Some("Verification succeeded for blk_6996194389878584395"),
    Some(
        "BLOCK* NameSystem.addStoredBlock: blockMap updated: 10.251.31.85:50010 is added to blk_-7017553867379051457 size 67108864",
    ),
    Some(
        "BLOCK* NameSystem.addStoredBlock: blockMap updated: 10.251.107.19:50010 is added to blk_-3249711809227781266 size 67108864",
    ),
    Some(
        "BLOCK* NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_200811092030_0002_r_000296_0/part-00296. blk_-6620182933895093708",
    ),
    Some(
        "BLOCK* NameSystem.allocateBlock: /user/root/sortrand/_temporary/_task_200811092030_0002_r_000318_0/part-00318. blk_2096692261399680562",
    ),
    Some("PacketResponder failed for blk_6996194389878584395"),
    Some("PacketResponder failed for blk_-1547954353065580372"),
    None,
    Some(""),
    Some(
        "at 2024-01-02T03:04:05.123Z user 5a7b1c9e-1111-2222-3333-444455556666 did (12) x=-5, y=+7 0xFF",
    ),
    Some(
        "at 2024-01-03 03:04:06 user 5a7b1c9e-1111-2222-3333-444455556667 did (13) x=-6, y=+8 0xFE",
    ),
];

/// Lines of two hosts, of which one is empty and one is missing.
pub fn lines() -> (Value, Vec<Value>) {
    let properties = json!({
        "id": {"type": "integer"}, "m": {"type": "keyword"}, "t": {"type": "text"}, "h": {"type": "keyword"},
        "n": {"type": "integer"},
    });
    let sources = LINES.iter().zip(1..).map(|(line, id)| {
        let host = if id % 2 == 1 { "a" } else { "b" };
        let mut source = json!({"id": id, "h": host, "n": id * 10 - 10});
        if let Some(line) = line {
            source["m"] = (*line).into();
            source["t"] = (*line).into();
        }
        source
    });
    (properties, sources.collect())
}

/// People, their bosses and their friends.
pub fn staff() -> (Value, Vec<Value>) {
    let properties = json!({
        "id": {"type": "integer"}, "name": {"type": "keyword"}, "boss": {"type": "keyword"},
        "friends": {"type": "keyword"}, "pay": {"type": "integer"},
    });
    let sources = vec![
        json!({"id": 1, "name": "Dev", "boss": "Eliot", "friends": ["Ron", "Asya"], "pay": 10}),
        json!({"id": 2, "name": "Eliot", "boss": "Ron", "pay": 20}),
        json!({"id": 3, "name": "Ron", "boss": "Andrew", "friends": "Dev", "pay": 30}),
        json!({"id": 4, "name": "Andrew", "pay": 40}),
        json!({"id": 5, "name": "Asya", "boss": "Ron", "friends": ["Dan"], "pay": 25}),
        json!({"id": 6, "name": "Dan", "boss": "Andrew", "pay": 35}),
    ];
    (properties, sources)
}

/// Rows that name some of the people.
pub fn travellers() -> (Value, Vec<Value>) {
    let properties = json!({
        "id": {"type": "integer"}, "who": {"type": "keyword"}, "air": {"type": "keyword"}, "many": {"type": "keyword"},
    });
    let sources = vec![
        json!({"id": 1, "who": "x", "air": "Dev", "many": ["Dev", "Asya"]}),
        json!({"id": 2, "who": "y", "air": "Dan"}),
        json!({"id": 3, "who": "z"}),
    ];
    (properties, sources)
}
