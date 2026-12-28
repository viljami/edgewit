use rstest::rstest;
mod linked;

use serde_json::{Value, json};

use super::Table;
use crate::{
    mapping::{FieldType, Mappings},
    ppl::{
        command::Command,
        field_not_found,
        parser::{Query, parse},
    },
    sql::{SqlError, rows::Column},
};

fn table() -> Table {
    let mappings = Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"}, "n": {"type": "long"}, "ts": {"type": "date"},
        "o": {"properties": {"x": {"type": "keyword"}}},
    }}))
    .unwrap_or_default();
    Table::of_sources(
        &mappings,
        &[
            json!({"k": "a", "n": 5, "ts": "2024-01-02T03:04:05.120Z", "o": {"x": "p"}}),
            json!({"k": "b", "n": 7}),
            json!({"k": "c"}),
        ],
    )
}

fn after(query: &str) -> Result<(Vec<String>, Vec<Vec<Value>>), SqlError> {
    let commands = parse(&format!("source=a | {query}"))
        .unwrap_or_else(|error| panic!("{error:?}"))
        .commands;
    let done = table().apply(&commands)?;
    let rows = done.rows();
    Ok((
        done.columns.into_iter().map(|column| column.name).collect(),
        rows,
    ))
}

#[test]
fn the_source_shows_top_level_fields() {
    let found = table();

    assert_eq!(
        found
            .columns
            .iter()
            .map(|column| column.name.as_str())
            .collect::<Vec<_>>(),
        ["k", "n", "o", "ts"]
    );
    assert_eq!(
        found.rows()[0],
        [
            json!("a"),
            json!(5),
            json!({"x": "p"}),
            json!("2024-01-02 03:04:05.12")
        ]
    );
}

#[test]
fn commands_pick_filter_order_and_rename() {
    let found = after("fields k, o.x, n | where n > 4 | sort - n | rename o.x as x | head 1");

    assert_eq!(
        found,
        Ok((
            vec!["k".into(), "x".into(), "n".into()],
            vec![vec![json!("b"), Value::Null, json!(7)]]
        ))
    );
}

#[test]
fn dropping_an_object_keeps_its_fields_in_its_place() {
    let found = after("fields - o, ts");

    assert_eq!(
        found.map(|(names, _)| names),
        Ok(vec!["k".into(), "n".into(), "o.x".into()])
    );
}

#[test]
fn a_field_dropped_earlier_is_not_found() {
    assert_eq!(after("fields k | where n > 0"), Err(field_not_found("n")));
}

#[test]
fn groups_show_under_their_aliases() {
    let groups = Table::of_groups(
        vec![
            Column {
                alias: Some("c".into()),
                ..Column::plain("count()", FieldType::Long)
            },
            Column::plain("k", FieldType::Keyword),
        ],
        vec![vec![json!(2), json!("a")], vec![json!(1), json!("b")]],
    );

    let sorted = groups.apply(
        &parse("source=a | sort c")
            .map(|query| query.commands)
            .unwrap_or_default(),
    );

    assert_eq!(
        sorted.map(|table| table.rows()),
        Ok(vec![vec![json!(1), json!("b")], vec![json!(2), json!("a")]])
    );
}

#[test]
fn a_name_that_is_taken_gets_a_number() {
    let found = after("stats count() by k, k, k | head 1");

    assert_eq!(
        found,
        Ok((
            vec!["count()".into(), "k".into(), "k0".into(), "k1".into()],
            vec![vec![json!(1), json!("a"), json!("a"), json!("a")]]
        ))
    );
}

/// Five rows with numbers, texts and an object, each field missing somewhere.
fn five() -> Table {
    let mappings = Mappings::parse(&json!({"properties": {
        "id": {"type": "integer"}, "n": {"type": "long"}, "p": {"type": "double"}, "k": {"type": "keyword"},
        "t": {"type": "text"}, "ts": {"type": "date"}, "b": {"type": "boolean"},
        "o": {"properties": {"a": {"type": "long"}, "c": {"type": "keyword"}}},
    }}))
    .unwrap_or_default();
    Table::of_sources(
        &mappings,
        &[
            json!({"_id": "1", "id": 1, "n": 5, "p": 1.5, "k": "red", "t": "GET /a?x=1 200",
                   "ts": "2024-01-01T10:00:00Z", "b": true, "o": {"a": 1, "c": "x"}}),
            json!({"_id": "2", "id": 2, "p": 2.25, "k": "blue", "t": "POST /b 404",
                   "ts": "2024-01-02T10:00:00Z", "b": false, "o": {"a": 2}}),
            json!({"_id": "3", "id": 3, "n": 7, "k": "red", "t": "GET /c 500",
                   "ts": "2024-01-03T10:00:00Z", "o": {"c": "y"}}),
            json!({"_id": "4", "id": 4, "n": 1, "p": 4.0, "t": "nothing here",
                   "ts": "2024-01-04T10:00:00Z", "b": true}),
            json!({"_id": "5", "id": 5, "n": 9, "p": 0.5, "k": "blue",
                   "ts": "2024-01-05T10:00:00Z", "b": false, "o": {"a": 5, "c": "z"}}),
        ],
    )
}

/// The rows of the index `name`: the five, or few that go with them.
fn index(name: &str) -> Table {
    let (properties, sources) = match name {
        "colors" => (
            json!({"k": {"type": "keyword"}, "hex": {"type": "keyword"}, "n": {"type": "long"},
                   "id": {"type": "integer"}, "w": {"type": "double"}}),
            vec![
                json!({"k": "red", "hex": "f00", "n": 100, "id": 1, "w": 1.5}),
                json!({"k": "red", "hex": "e00", "n": 101, "id": 2}),
                json!({"k": "green", "hex": "0f0", "n": 102, "id": 3, "w": 2.5}),
                json!({"hex": "000", "n": 1, "id": 4}),
            ],
        ),
        "numbers" => (
            json!({"k": {"type": "long"}, "z": {"type": "keyword"}, "id": {"type": "integer"}}),
            vec![
                json!({"k": 7, "z": "a", "id": 1}),
                json!({"k": 8, "z": "b", "id": 9}),
            ],
        ),
        "first" => (
            json!({"@timestamp": {"type": "date"}, "v": {"type": "long"}}),
            vec![
                json!({"@timestamp": "2024-01-01T10:00:00Z", "v": 1}),
                json!({"@timestamp": "2024-01-03T10:00:00Z", "v": 3}),
            ],
        ),
        "second" => (
            json!({"@timestamp": {"type": "date"}, "v": {"type": "long"}, "u": {"type": "keyword"}}),
            vec![
                json!({"@timestamp": "2024-01-02T10:00:00Z", "v": 2, "u": "x"}),
                json!({"v": 4, "u": "y"}),
            ],
        ),
        "events" => events(),
        "fx" => mixed(),
        "tw" => months(),
        "lg" => linked::lines(),
        "emp" => linked::staff(),
        "trav" => linked::travellers(),
        _ => return five(),
    };
    let mappings = Mappings::parse(&json!({ "properties": properties })).unwrap_or_default();
    let sources: Vec<Value> = sources
        .into_iter()
        .zip(1..)
        .map(|(mut source, id)| {
            source["_id"] = id.to_string().into();
            source
        })
        .collect();
    Table::of_sources(&mappings, &sources)
}

/// Rows with times, nulls, objects and, in `l`, lists of `nested` ones.
fn events() -> (Value, Vec<Value>) {
    let times = [
        "2024-01-01T10:00:00Z",
        "2024-01-01T10:00:40Z",
        "2024-01-01T10:01:10Z",
        "2024-01-01T10:03:00Z",
        "2024-01-01T10:03:59Z",
        "2024-01-01T11:00:00Z",
        "2024-01-02T10:00:00Z",
    ];
    let mut sources = vec![
        json!({"k": "a", "h": "u", "n": 10, "p": 1.5, "b": true, "l": [{"x": 0, "y": "y0"}, {"x": 1, "y": "y1"}]}),
        json!({"k": "b", "h": "u", "n": 20, "p": 2.5, "b": false, "l": {"x": 5, "y": "y5"}}),
        json!({"k": "a", "h": "v", "n": 35, "b": true}),
        json!({"k": "c", "h": "v", "n": 40, "p": 9.25}),
        json!({"h": "u", "n": 55, "p": -3.5, "b": true}),
        json!({"k": "a", "h": "u", "p": 120.0, "b": false}),
        json!({"k": "b", "h": "v", "n": -7, "p": 33.0, "b": true}),
        json!({"k": "b", "n": 100, "p": 0.5, "b": false, "v": [3, 4]}),
    ];
    for (source, id) in sources.iter_mut().zip(1..) {
        source["id"] = id.into();
        source["o"] = json!({"a": id * 2});
    }
    for (source, time) in sources.iter_mut().zip(times) {
        source["@timestamp"] = time.into();
    }
    let properties = json!({
        "id": {"type": "integer"}, "@timestamp": {"type": "date"}, "k": {"type": "keyword"},
        "h": {"type": "keyword"}, "n": {"type": "integer"}, "p": {"type": "double"}, "b": {"type": "boolean"},
        "v": {"type": "integer"}, "o": {"properties": {"a": {"type": "integer"}}},
        "l": {"type": "nested", "properties": {"x": {"type": "integer"}, "y": {"type": "keyword"}}},
    });
    (properties, sources)
}

/// Three rows with a list, an address, an exact time and JSON texts.
fn mixed() -> (Value, Vec<Value>) {
    let properties = json!({
        "id": {"type": "integer"}, "n": {"type": "long"}, "k": {"type": "keyword"}, "tags": {"type": "keyword"},
        "ip": {"type": "ip"}, "ts": {"type": "date"}, "j": {"type": "keyword"},
    });
    let sources = vec![
        json!({"id": 1, "n": 5, "k": "blue", "tags": ["x", "y"], "ip": "10.1.1.1", "ts": "2024-01-02T03:04:05Z",
               "j": r#"{"a":{"b":1}}"#}),
        json!({"id": 2, "k": "", "tags": "z", "ip": "192.168.0.1", "ts": "2024-07-02T13:04:05.123Z", "j": "[1,2]"}),
        json!({"id": 3, "n": -7}),
    ];
    (properties, sources)
}

/// Numbers of three days, and of other months and years.
fn months() -> (Value, Vec<Value>) {
    let times = [
        "2024-07-01T00:00:00Z",
        "2024-07-01T06:10:00Z",
        "2024-07-01T12:30:00Z",
        "2024-07-02T06:20:00Z",
        "2024-07-02T18:00:00Z",
        "2024-07-03T00:00:05Z",
        "2024-07-03T12:45:00Z",
        "2024-06-15T06:00:00Z",
        "2024-02-29T12:00:00Z",
        "2023-07-02T06:00:00Z",
        "2023-01-31T23:59:59Z",
    ];
    let sources = times.iter().zip(1..).map(|(time, n)| {
        let h = if n % 2 == 1 { "a" } else { "b" };
        json!({"@timestamp": time, "h": h, "n": n})
    });
    let properties = json!({
        "@timestamp": {"type": "date"}, "h": {"type": "keyword"}, "n": {"type": "integer"},
    });
    (properties, sources.collect())
}

/// The rows of `query`, each search read whole.
pub fn answer(query: &Query) -> Result<Table, SqlError> {
    let mut table = if query.index.is_empty() {
        Table::empty()
    } else {
        index(&query.index).called(&query.index)
    };
    if let Some(alias) = &query.alias {
        table = table.called(alias);
    }
    let filter = query.filter.clone().map(Command::Where);
    after_all(table, &filter.into_iter().collect::<Vec<_>>())
        .and_then(|table| after_all(table, &query.commands))
}

fn after_all(mut table: Table, commands: &[Command]) -> Result<Table, SqlError> {
    for command in commands {
        let mut found = Vec::new();
        if let Command::AppendPipe(inner) = command {
            found.push(after_all(table.clone(), inner)?);
        }
        for search in command.searches() {
            found.push(answer(search)?);
        }
        table = table.step(command.clone(), found)?;
    }
    Ok(table)
}

/// The names of the columns and the rows of `query`, which may leave out the source of the five rows, or the error's
/// kind and details.
fn shown(query: &str) -> String {
    let starts = [
        "source=",
        "|",
        "multisearch",
        "union",
        "makeresults",
        "graphlookup",
    ];
    let query = if starts.iter().any(|start| query.starts_with(start)) {
        query.to_owned()
    } else {
        format!("source=a | {query}")
    };
    match parse(&query).and_then(|query| answer(&query)) {
        Ok(done) => {
            let done = done.finished();
            let names: Vec<&str> = done
                .columns
                .iter()
                .map(|column| column.name.as_str())
                .collect();
            format!(
                "{} {}",
                names.join(","),
                Value::from(done.rows().into_iter().map(Value::from).collect::<Vec<_>>())
            )
        }
        Err(error) => format!("{}: {}", error.kind, error.details),
    }
}

/// Compares what each of `cases` shows with what it should.
pub fn check(cases: &[(&str, &str)]) {
    let wrong: Vec<_> = cases
        .iter()
        .map(|(query, expected)| (*query, *expected, shown(query)))
        .filter(|(_, expected, found)| expected != found)
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[rstest]
#[case::a_longer_number("fields n, p | fillnull with 0.5", &["DOUBLE", "DOUBLE"])]
#[case::the_same_type("fields b | fillnull with true", &["BOOLEAN"])]
#[case::a_shorter_number("fields n, p | fillnull with 1", &["LONG", "DOUBLE"])]
#[case::a_date_is_a_text("fields ts | fillnull with 'x'", &["STRING"])]
#[case::whole_sums("fields id, k | addcoltotals", &["LONG", "STRING"])]
#[case::sums("fields id, p | addtotals", &["INTEGER", "DOUBLE", "DOUBLE"])]
#[case::averages("fields id | trendline sma(2, id)", &["INTEGER", "DOUBLE"])]
#[case::lists("fields id, t | rex field=t '(?<a>.)' max_match=2", &["INTEGER", "STRING", "ARRAY"])]
#[case::flags("fields b | mvcombine b | expand b", &["BOOLEAN"])]
#[case::numbers("fields n | mvcombine n | expand n", &["LONG"])]
#[case::fractions("fields p | mvcombine p | expand p", &["DOUBLE"])]
#[case::objects("fields o | mvcombine o | expand o", &["STRUCT"])]
#[case::texts_after_a_null("fields k | sort k | stats list(k) as l | expand l", &["STRING"])]
#[case::months("fields ts | bin ts span=1mon", &["STRING"])]
#[case::hours("fields ts | bin ts span=1h", &["TIMESTAMP"])]
#[case::texts("fields id | transpose 1", &["STRING", "STRING"])]
fn a_command_gives_its_columns_types(#[case] commands: &str, #[case] expected: &[&str]) {
    let query =
        parse(&format!("source=a | {commands}")).unwrap_or_else(|error| panic!("{error:?}"));
    let done = five()
        .apply(&query.commands)
        .unwrap_or_else(|error| panic!("{error:?}"));
    let kinds: Vec<_> = done
        .columns
        .iter()
        .map(|column| column.kind.core())
        .collect();

    assert_eq!(kinds, expected);
}

#[test]
fn a_lookup_shows_what_the_other_index_shows() {
    let found = shown("source=colors | fields id | lookup rows id | head 1");
    let (names, _) = found.split_once(' ').unwrap_or_default();
    assert!(names.split(',').any(|name| name == "o"), "{names}");
    assert!(!names.contains("o."), "{names}");
}
