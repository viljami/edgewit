//! PPL's `patterns` and `graphlookup`, as OpenSearch 3.10.1's SQL plugin answers them. ADR 0417 has what it answers
//! otherwise.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/commands/index/>

use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, unique_name},
    ppl_rows::{names, put_docs},
    sql_full_text::line,
    sql_functions::ppl,
};

/// What log lines have in common.
const PATTERNS: &[&str] = &[
    "source=lg | patterns m method=brain mode=aggregation buffer_limit=0 max_sample_count=1 | fields patterns_field, pattern_count",
    "source=lg | patterns m method=brain mode=aggregation variable_count_threshold=1 | fields patterns_field, pattern_count",
    "source=lg | patterns m method=brain mode=aggregation frequency_threshold_percentage=0.9 | fields patterns_field, pattern_count",
    "source=lg | patterns m method=brain mode=aggregation variable_count_threshold=1 frequency_threshold_percentage=1.0 | fields patterns_field, pattern_count",
    "source=lg | patterns m method=brain mode=aggregation variable_count_threshold=0 | fields patterns_field, pattern_count",
    "source=lg | patterns m method=brain mode=aggregation buffer_limit=5 max_sample_count=1 show_numbered_token=true | fields patterns_field, pattern_count, tokens",
    "source=lg | patterns m mode=aggregation | fields patterns_field, pattern_count",
    "source=lg | patterns m by h mode=aggregation | fields h, patterns_field, pattern_count",
    "source=lg | patterns m by h mode=aggregation method=brain | fields h, patterns_field, pattern_count",
    "source=lg | patterns m by h method=brain | sort id | fields id, h, patterns_field",
    "source=lg | patterns m by n mode=aggregation pattern='.+' | fields n, patterns_field, pattern_count, sample_logs",
    "source=lg | patterns m method=brain mode=aggregation show_numbered_token=true | fields tokens",
    "source=lg | patterns m mode=aggregation show_numbered_token=true | fields tokens | head 1",
    "source=lg | eval m = '   ' | patterns m mode=aggregation",
    "source=lg | eval m = '   ' | patterns m mode=aggregation show_numbered_token=true",
    "source=lg | eval m = '   ' | patterns m method=brain mode=aggregation show_numbered_token=true",
    "source=lg | eval m = '   ' | patterns m method=brain show_numbered_token=true | head 1 | fields patterns_field, tokens",
    "source=lg | eval tokens = 1 | patterns m show_numbered_token=true | sort id | head 1",
    "source=lg | sort id | patterns m | fields id, patterns_field",
    "source=lg | sort id | patterns m method=simple_pattern mode=label new_field='p' | fields id, p",
    "source=lg | sort id | patterns m method=simple_pattern pattern='[0-9]+' | fields id, patterns_field",
    "source=lg | patterns m mode=aggregation max_sample_count=0 | sort patterns_field",
    "source=lg | sort id | patterns m method=brain | fields id, patterns_field",
    "source=lg | patterns m method=brain mode=aggregation new_field='pp' | fields pp, pattern_count",
    "source=lg | where id > 100 | patterns m method=brain mode=aggregation",
    "source=lg | where id > 100 | patterns m",
    "source=lg | where id = 9 | patterns m method=brain mode=aggregation",
    "source=lg | where id = 9 | patterns m method=brain",
    "source=lg | where id = 10 | patterns m method=brain mode=aggregation",
    "source=lg | sort id | head 2 | patterns t | fields id, patterns_field",
    "source=lg | sort id | head 2 | patterns t method=brain | fields id, patterns_field",
    "source=lg | patterns n",
    "source=lg | patterns n method=brain",
    "source=lg | patterns zz",
    "source=lg | patterns m by h, n mode=aggregation | head 1",
    "source=lg | patterns m pattern='zzz' | sort id | head 1 | fields patterns_field",
    "source=lg | patterns lower(m) | sort id | head 1 | fields patterns_field",
    "source=lg | sort id | patterns m | head 1",
    "source=lg | patterns m new_field='m' | sort id | head 1",
    "source=lg | patterns m by h | sort id | head 1",
    "source=lg | eval patterns_field = 'x' | patterns m | sort id | head 1",
    "source=lg | patterns m method=brain mode=aggregation max_sample_count=3 variable_count_threshold=3 | stats sum(pattern_count)",
    "source=lg | eval g = id % 3 | patterns m by g mode=aggregation method=brain | fields g, patterns_field, pattern_count",
    "source=lg | where id >= 9 | patterns m by h mode=aggregation method=brain | fields h, patterns_field, pattern_count",
    "source=lg | where id >= 7 | patterns m by h mode=aggregation method=brain | fields h, patterns_field, pattern_count",
    "source=lg | patterns t by h mode=aggregation method=brain | fields h, patterns_field, pattern_count",
    "source=lg | patterns m pattern='' | head 1 | fields patterns_field",
    "source=lg | patterns zz.a",
    "source=lg | patterns m by zz mode=aggregation",
    "source=lg | patterns m by zz method=brain",
    "source=lg | sort id | patterns m show_numbered_token=true | fields id, patterns_field, tokens",
    "source=lg | sort id | patterns m method=brain show_numbered_token=true | fields id, patterns_field, tokens",
];

/// Documents that lead on to others.
const GRAPH: &[&str] = &[
    "source=trav | sort id | graphlookup emp start=null edge=boss-->name as r",
    "source=trav | sort id | graphlookup emp start=air edge=boss-->name as r",
    "source=trav | sort id | graphLookup emp start=air edge=boss-->name maxDepth=1 as r",
    "source=trav | sort id | graphLookup emp start=air edge=boss-->name maxDepth=1 depthField=lvl as r",
    "source=trav | sort id | graphLookup emp start=air edge=boss-->name depthField=lvl as r",
    "source=trav | sort id | graphLookup emp start=air edge=boss<->name as r",
    "source=trav | sort id | graphLookup emp start=air edge=boss<->name maxDepth=1 as r",
    "source=trav | sort id | graphLookup emp start=air edge=friends-->name as r",
    "source=trav | sort id | graphLookup emp start=air edge=friends-->name supportArray=true as r",
    "source=trav | sort id | graphLookup emp start=many edge=boss-->name supportArray=true as r",
    "source=trav | sort id | graphLookup emp start=many edge=boss-->name as r",
    "source=trav | sort id | graphLookup emp start=air edge=boss-->name filter=(pay > 20) as r",
    "source=trav | sort id | graphLookup emp start=air edge=boss-->name batchMode=true as r",
    "source=trav | sort id | graphLookup emp start=air edge=boss-->name batchMode=true usePIT=true depthField=d as r",
    "source=trav | sort id | graphLookup emp start=air edge=boss-->name usePIT=true as r",
    r#"graphlookup emp start="Dev" edge=boss-->name as r"#,
    r#"graphlookup emp start="nobody" edge=boss-->name as r"#,
    "source=trav | graphLookup emp start=zz edge=boss-->name as r",
    "source=trav | sort id | graphLookup emp start=air edge=boss-->name as id",
    "source=trav | sort id | graphLookup emp start=id edge=id-->pay as r",
    "source=trav | sort id | graphLookup emp start=air edge=boss-->name maxDepth=-1 as r",
    "source=trav | sort id | graphLookup emp start=air edge=boss-->name depthField=name as r",
    "source=trav | sort id | graphLookup emp start=air edge=boss<->name filter=(pay > 20) depthField=x as r",
    "source=trav | sort id | graphLookup emp start=air edge=name-->boss as r",
    "source=trav | sort id | head 1 | graphLookup emp start=air edge=boss-->name as r | fields who, r",
    "source=trav | sort id | graphlookup emp start=air edge=boss-->name maxDepth=5 depthField=d as r",
    "source=trav | sort id | graphlookup emp start=air edge=boss<->name maxDepth=5 depthField=d as r",
    "source=trav | sort id | graphlookup emp start=air edge=friends<->name maxDepth=2 depthField=d as r",
    "source=trav | sort id | graphlookup emp start=many edge=boss-->name maxDepth=1 batchMode=true depthField=d as r",
    "source=trav | sort id | graphlookup emp start=many edge=friends-->boss maxDepth=3 as r",
    "source=trav | sort id | graphlookup emp start=id edge=id-->id maxDepth=3 as r",
    "source=trav | sort id | graphlookup emp start=id edge=pay-->id as r | fields id, r",
    "source=trav | sort id | graphlookup emp start=air edge=boss-->name as r | where id = 1 | fields r",
    "source=trav | sort id | graphlookup emp start=air edge=boss-->name as r | eval n = array_length(r) | fields id, n",
    "source=trav | sort id | graphlookup emp start=zz edge=boss-->name batchMode=true as r",
    "source=trav | where id > 5 | graphlookup emp start=air edge=boss-->name as r",
    "source=trav | where id > 5 | graphlookup emp start=air edge=boss-->name batchMode=true as r",
    "source=trav | sort id | fields who | graphlookup emp start=air edge=boss-->name as r",
    r#"graphlookup emp start="Dev" edge=boss-->name maxDepth=9 depthField=d as r"#,
    r#"graphlookup emp start="Dev" edge=boss-->name maxDepth=9 filter=(pay < 40) as r"#,
    "graphlookup emp start=1 edge=id-->id as r",
    r#"graphlookup emp start="1" edge=pay-->id as r | fields r"#,
    r#"graphlookup emp start="Dev" edge=boss-->name as r | eval a = 1"#,
    r#"graphlookup emp start="Dev" edge=boss-->name batchMode=true as r"#,
    "source=trav | sort id | graphlookup emp start=air edge=boss-->name filter=(zz > 1) as r",
];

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
fn lines() -> (Value, Vec<Value>) {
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
fn staff() -> (Value, Vec<Value>) {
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
fn travellers() -> (Value, Vec<Value>) {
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

/// Puts each of `kept`, asks the queries, and compares the answers.
async fn compare(name: &str, queries: &[&str], kept: Vec<(&str, (Value, Vec<Value>))>) {
    let mut indices = Vec::new();
    for (kept, (fields, docs)) in kept {
        let index = unique_name(&format!("ppl-{kept}"));
        let mapping =
            json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": fields}});
        put_docs(&index, &mapping, &docs).await;
        indices.push((kept, index));
    }
    let mut answers = Vec::new();
    for query in queries {
        let mut asked = (*query).to_owned();
        for (kept, index) in &indices {
            for before in ["source=", "graphlookup ", "graphLookup "] {
                asked = asked.replace(&format!("{before}{kept} "), &format!("{before}{index} "));
            }
        }
        let answer = ppl(&asked).await;
        answers.push(format!(
            "{query}\n    {}\n    {}",
            names(&answer.1),
            line(&answer)
        ));
    }
    for (_, index) in &indices {
        delete_index_quietly(index).await;
    }

    insta::assert_snapshot!(name, answers.join("\n"));
}

#[tokio::test]
async fn patterns_of_lines() {
    compare("ppl_finds_patterns", PATTERNS, vec![("lg", lines())]).await;
}

#[tokio::test]
async fn documents_that_lead_on() {
    let kept = vec![("emp", staff()), ("trav", travellers())];
    compare("ppl_follows_documents", GRAPH, kept).await;
}
