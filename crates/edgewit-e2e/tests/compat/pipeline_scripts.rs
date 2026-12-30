//! Scripts in ingest pipelines: the `script` processor and the `if` of every processor, as OpenSearch 3.10.1 runs them. ADR 0487
//! has what they answer otherwise.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/script/>

use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
    script_updates::line,
};

const FAILURE: &str = "{{{_ingest.on_failure_message}}}|{{{_ingest.on_failure_processor_type}}}|{{{_ingest.on_failure_processor_tag}}}";

fn script(source: &str) -> Value {
    json!({"script": {"source": source}})
}

/// A processor that sets `y` if `condition` holds.
fn when(condition: impl Into<Value>) -> Value {
    json!({"set": {"field": "y", "value": 1, "if": condition.into()}})
}

/// What `_simulate` answers for each list of processors, on a document with `n`, `t` and `o`.
async fn simulated(query: &str, all: Vec<Value>) -> String {
    let mut answers = Vec::new();
    for pipeline in all {
        let pipeline = match pipeline {
            Value::Array(_) => json!({"processors": pipeline}),
            Value::Object(fields) if fields.contains_key("processors") => Value::Object(fields),
            one => json!({"processors": [one]}),
        };
        let source = json!({"n": 1, "t": ["a"], "o": {"p": 1.5}});
        let doc = json!({"_index": "in", "_id": "1", "_source": source});
        let body = json!({"pipeline": pipeline, "docs": [doc]}).to_string();
        let path = format!("/_ingest/pipeline/_simulate{query}");
        let (status, mut answer) = call("POST", &path, Some(&body)).await;
        without_time(&mut answer);
        answers.push(format!("{pipeline}\n  {}", line((status, answer))));
    }
    answers.join("\n")
}

/// Takes the time of the run out of an answer.
fn without_time(answer: &mut Value) {
    match answer {
        Value::Object(fields) => {
            fields.remove("timestamp");
            fields.values_mut().for_each(without_time);
        }
        Value::Array(items) => items.iter_mut().for_each(without_time),
        _ => {}
    }
}

#[tokio::test]
async fn a_script_changes_a_document_in_a_pipeline() {
    let all = vec![
        json!({"script": {"source": "ctx.n += params.b", "params": {"b": 5}}}),
        json!({"script": "ctx.n = 7"}),
        script("ctx.k = ctx.keySet().stream().sorted().collect(Collectors.toList())"),
        script("ctx.x = ctx._ingest; ctx.y = ctx._source"),
        script("ctx._index = 'other'; ctx._id = 5; ctx._routing = 'r'"),
        script("ctx.remove('_index'); ctx._id = null"),
        script("ctx.clear()"),
        script(
            "ctx.a = Processors.bytes('1kb'); ctx.b = Processors.lowercase('AB'); ctx.c = Processors.uppercase('ab'); \
             ctx.d = Processors.json('{\"a\":[1,null]}'); ctx.e = Processors.urlDecode('a%20b+c')",
        ),
        script(
            "ctx.o.j = '{\"q\":1}'; Processors.json(ctx.o, 'j'); ctx.t = 'x'.sha1() + 'x'.sha256()",
        ),
        script("ctx.a = Processors.bytes('zz')"),
        script("ctx.a = Processors.urlDecode('a%zz')"),
        script("Processors.json(ctx, 'zz')"),
        script("throw new IllegalArgumentException('x')"),
        script("ctx.a = ctx"),
        json!({"script": {"source": "ctx.q = 1; throw new RuntimeException('x')", "ignore_failure": true}}),
        json!({"script": {"source": "ctx.q = 1; ctx.zz.y = 1", "tag": "t1", "on_failure": [{"set": {"field": "e", "value": FAILURE}}]}}),
        json!({"processors": [script("ctx.q = 1 / (ctx.n - 1)")], "on_failure": [{"set": {"field": "e", "value": FAILURE}}]}),
    ];
    insta::assert_snapshot!("pipeline_scripts_run", simulated("", all).await);
}

#[tokio::test]
async fn a_condition_chooses_what_a_processor_runs_on() {
    let handler = json!([{"set": {"field": "e", "value": FAILURE}}]);
    let failing = |options: Value| {
        let mut set = when("ctx.zz.y == 2");
        for (name, value) in options.as_object().into_iter().flatten() {
            set["set"][name] = value.clone();
        }
        set
    };
    let all = vec![
        when("ctx.n == 1"),
        when("ctx.n == 2"),
        when("ctx.zz?.y == 2"),
        when("if (ctx.n == 1) { return true } return false"),
        when("int x = 1;"),
        when("ctx.t.contains('a') && ctx.t.size() == 1 && ctx.t[0] == 'a' && ctx.o.p > 1"),
        when("ctx.containsKey('_index') && !ctx.containsKey('_ingest')"),
        when(json!({"source": "ctx.n > params.min", "params": {"min": 0}})),
        when(Value::Null),
        when("ctx.n"),
        when("ctx.n = 5; return true"),
        when("ctx.o.put('a', 1); return true"),
        when("ctx.t.add('a'); return true"),
        when("ctx.remove('n'); return true"),
        failing(json!({"ignore_failure": true})),
        failing(json!({"on_failure": handler, "tag": "t"})),
        json!({"processors": [failing(json!({"tag": "t"}))], "on_failure": handler}),
        json!([{"drop": {"if": "ctx.n == 1"}}, when("true")]),
        json!({"foreach": {"field": "t", "processor": {"uppercase": {"field": "_ingest._value", "if": "ctx._ingest == null"}}}}),
    ];
    insta::assert_snapshot!("pipeline_conditions", simulated("", all).await);
}

#[tokio::test]
async fn a_verbose_run_shows_conditions() {
    let all = vec![
        json!([
            {"set": {"field": "y", "value": 1, "if": "ctx.n > 1", "tag": "t", "description": "d"}},
            when("ctx.n < 2"),
            {"rename": {"field": "zz", "target_field": "b", "if": "true", "ignore_failure": true}}
        ]),
        json!({"drop": {"if": "ctx.n == 1"}}),
        when("ctx.zz.b"),
        json!({"processors": [when("ctx.zz.b")], "on_failure": [script("ctx.a = 1")]}),
        json!({"script": {"source": "ctx.zz.b()", "on_failure": [when("ctx.n == 1"), when("ctx.n == 2")]}}),
    ];
    let shown = simulated("?verbose=true", all).await;
    insta::assert_snapshot!("pipeline_conditions_verbose", shown);
}

#[tokio::test]
async fn a_pipeline_with_a_wrong_script_is_refused() {
    let id = unique_name("wrong-script");
    let tagged = json!({"set": {"field": "y", "value": 1, "if": "ctx.n ==", "tag": "q1"}});
    let mut answers = Vec::new();
    for processor in [
        script("ctx.q = "),
        json!({"script": {"source": "ctx.q = ", "tag": "abc"}}),
        script("return 5"),
        script("ctx.n"),
        script("new CIDR('10.0.0.0/8')"),
        json!({"script": {"id": "no-such-script"}}),
        json!({"script": {"source": "1", "lang": "zz"}}),
        json!({"script": {"source": "1", "lang": "mustache"}}),
        json!({"script": {}}),
        tagged,
        when("5"),
        when("'true'"),
        when(""),
        when(5),
        when("Processors.bytes('1b') == 1"),
        when(json!({"id": "no-such-script"})),
    ] {
        let body = json!({"processors": [processor]}).to_string();
        let answer = call("PUT", &format!("/_ingest/pipeline/{id}"), Some(&body)).await;
        answers.push(format!("{processor}\n  {}", line(answer)));
    }
    insta::assert_snapshot!("pipeline_scripts_refused", answers.join("\n"));
}

#[tokio::test]
async fn scripts_run_on_what_is_written() {
    let index = unique_name("piped");
    let stored = unique_name("piped-script");
    let source = json!({"script": {"lang": "painless", "source": "ctx.s = params.v"}});
    let of_script = format!("/_scripts/{stored}");
    ok("PUT", &of_script, Some(&source.to_string())).await;
    let pipeline = json!({"processors": [
        script("ctx.n++; ctx.m = ctx._id"),
        {"drop": {"if": "ctx.n > 5"}},
        {"script": {"source": "ctx._id = 'x' + ctx._id", "if": "ctx.n == 3"}},
        {"script": {"id": stored, "params": {"v": [1]}}}
    ]});
    let path = format!("/_ingest/pipeline/{index}");
    ok("PUT", &path, Some(&pipeline.to_string())).await;

    let shown = ok("GET", &path, None).await;
    let lines = [
        r#"{"index":{"_id":"1"}}"#,
        r#"{"n":1}"#,
        r#"{"index":{"_id":"2"}}"#,
        r#"{"n":2}"#,
        r#"{"index":{"_id":"3"}}"#,
        r#"{"n":7}"#,
        r#"{"index":{"_id":"4"}}"#,
        r#"{"n":"a"}"#,
        "",
    ];
    let to = format!("/{index}/_bulk?pipeline={index}&refresh=true");
    let written = ok("POST", &to, Some(&lines.join("\n"))).await;
    let items = written["items"].as_array().unwrap();
    let items: Vec<Value> = items
        .iter()
        .map(|item| {
            let item = &item["index"];
            json!([
                item["_id"],
                item["status"],
                item["result"],
                item["error"]["reason"]
            ])
        })
        .collect();
    let found = ok("GET", &format!("/{index}/_search?sort=n"), None).await;
    let hits = found["hits"]["hits"].as_array().unwrap();
    let hits: Vec<Value> = hits
        .iter()
        .map(|hit| json!([hit["_id"], hit["_source"]]))
        .collect();

    delete_index_quietly(&index).await;
    ok("DELETE", &path, None).await;
    ok("DELETE", &of_script, None).await;
    let shown = shown
        .to_string()
        .replace(&stored, "stored")
        .replace(&index, "id");
    let all = format!("{shown}\n{}\n{}", json!(items), json!(hits));
    insta::assert_snapshot!("pipeline_scripts_written", all);
}
