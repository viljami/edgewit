use rstest::rstest;
use serde_json::{Map, Value, json};

use super::Step;
use crate::{
    mapping::Mappings,
    ppl::{
        command::Command,
        parser::{Query, parse},
        subsearch::Subsearch,
        table::Table,
    },
    sql::SqlError,
};

/// Four indices, and queries on them with the rows that OpenSearch 3.10.1 answered, in the order of their texts.
/// `edgewit-e2e`'s `ppl_subsearches.rs` asks both servers.
const LIST: &str = include_str!("searches.json");

/// The indices of `query`, whole.
fn index(query: &Query, list: &Value) -> Table {
    let mut properties = Map::new();
    let mut docs = Vec::new();
    for name in query.index.split(',') {
        let index = &list["indices"][name];
        properties.extend(index["properties"].as_object().cloned().unwrap_or_default());
        docs.extend(index["docs"].as_array().cloned().unwrap_or_default());
    }
    let mappings = Mappings::parse(&json!({"properties": properties})).unwrap_or_default();
    let table = Table::of_sources(&mappings, &docs).called(&query.index);
    match &query.alias {
        Some(alias) => table.called(alias),
        None => table,
    }
}

/// `command` with a constant for each search in brackets that has one.
fn settled(command: Command, list: &Value) -> Command {
    command.told(&|search| {
        let table = after(index(&search.query, list), &search.query.commands, list).ok()?;
        search.constant(&table.columns, table.rows()).ok()?
    })
}

/// `table` after `commands`, each search read whole and none answered as a constant.
fn after(mut table: Table, commands: &[Command], list: &Value) -> Result<Table, SqlError> {
    for command in commands {
        let found = found(command, list)?;
        let searches = command.asked();
        let mut answers = Vec::new();
        for search in &searches {
            let (own, steps) = apart(search, &table, list)?;
            answers.push(table.answered(search, own, steps)?);
        }
        table = table.told(command.clone().numbered(&searches), found, answers)?;
    }
    Ok(table)
}

fn found(command: &Command, list: &Value) -> Result<Vec<Table>, SqlError> {
    let searches = command.searches().into_iter();
    let tables = searches.map(|search| after(index(search, list), &search.commands, list));
    tables.collect()
}

/// The rows of `search` before its first command that reads `around`, and the commands from there.
fn apart(search: &Subsearch, around: &Table, list: &Value) -> Result<(Table, Vec<Step>), SqlError> {
    let mut own = index(&search.query, list);
    let mut shape = own.clone();
    shape.cut(0);
    let mut steps: Vec<Step> = Vec::new();
    for command in &search.query.commands {
        let command = command.clone().around(&|name| {
            let is_own = shape.finds(name).is_some();
            around.finds(name).filter(|_| !is_own)
        });
        if steps.is_empty() && command.read_around().is_empty() {
            own = after(own, &[command], list)?;
            shape = own.clone();
            shape.cut(0);
            continue;
        }
        let command = settled(command, list);
        let found = found(&command, list)?;
        shape = shape
            .within(around)
            .step(command.clone(), found.clone())?
            .alone();
        steps.push((command, found));
    }
    Ok((own, steps))
}

fn answered(query: &str, list: &Value, has_constants: bool) -> Result<Vec<Vec<Value>>, SqlError> {
    let mut query = parse(query)?;
    if has_constants {
        let commands = query.commands.into_iter();
        query.commands = commands.map(|command| settled(command, list)).collect();
    }
    let table = after(index(&query, list), &query.commands, list)?;
    Ok(table.finished().rows())
}

#[rstest]
#[case::looked_up(false)]
#[case::as_constants(true)]
fn searches_in_brackets_answer_for_each_row_around_them(#[case] has_constants: bool) {
    let list: Value = serde_json::from_str(LIST).unwrap_or_default();
    let cases = list["cases"].as_array().cloned().unwrap_or_default();
    let mut wrong = Vec::new();
    for case in &cases {
        let query = case[0].as_str().unwrap_or_default();
        // A full-text function is the search's.
        if query.contains("match(") {
            continue;
        }
        let shown = match answered(query, &list, has_constants) {
            Ok(rows) => {
                let mut rows: Vec<Value> = rows.into_iter().map(Value::from).collect();
                rows.sort_by_cached_key(Value::to_string);
                Value::from(rows)
            }
            Err(error) => error.details.into(),
        };
        let mut expected = case[1].clone();
        if let Some(rows) = expected.as_array_mut() {
            rows.sort_by_cached_key(Value::to_string);
        }
        if shown != expected {
            wrong.push(format!("{query}\n  {expected}\n  {shown}"));
        }
    }

    assert!(cases.len() > 100);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The kind and the details of the error of `query`.
fn refused(query: &str) -> (String, String) {
    let list: Value = serde_json::from_str(LIST).unwrap_or_default();
    let error = answered(query, &list, false).err();
    let error = error.unwrap_or_else(|| panic!("{query} answers"));
    (error.kind, error.details)
}

const COLUMNS: &str = "The number of columns in the left hand side of an IN subquery does not match the number of columns in the output of subquery";

#[rstest]
#[case::two_columns(
    "source=LEFT | where k in [source=RIGHT | fields id, k]",
    "SemanticCheckException",
    COLUMNS
)]
#[case::one_column(
    "source=LEFT | where (id, k) in [source=RIGHT | fields k]",
    "SemanticCheckException",
    COLUMNS
)]
#[case::a_value_of_two(
    "source=LEFT | eval c = [source=RIGHT | where v = w | fields id, k]",
    "IllegalArgumentException",
    "A search in brackets that stands for a value must have one column, but has 2"
)]
#[case::two_rows(
    "source=LEFT | eval c = [source=RIGHT | where RIGHT.k = LEFT.k | fields w]",
    "IllegalArgumentException",
    "A search in brackets that stands for a value must have at most one row"
)]
#[case::no_field(
    "source=LEFT | where exists [source=RIGHT | where RIGHT.k = LEFT.k and nope = 1]",
    "IllegalArgumentException",
    "Field [nope] not found."
)]
#[case::no_condition(
    "source=LEFT | where exists [source=RIGHT | where v + w]",
    "SemanticCheckException",
    "A condition must be a boolean, but got [LONG]"
)]
fn a_search_in_brackets_that_cannot_answer_is_refused(
    #[case] query: &str,
    #[case] kind: &str,
    #[case] details: &str,
) {
    assert_eq!(refused(query), (kind.to_owned(), details.to_owned()));
}

#[test]
fn nothing_of_the_search_stays_in_the_rows() {
    let list: Value = serde_json::from_str(LIST).unwrap_or_default();
    let query = "source=LEFT | eval c = [source=RIGHT | where RIGHT.k = LEFT.k | eval d = v | stats count(d)]";
    let query = parse(query).unwrap_or_else(|error| panic!("{error:?}"));
    let table = after(index(&query, &list), &query.commands, &list);
    let table = table.unwrap_or_else(|error| panic!("{error:?}"));

    let lent = |name: &str| name.starts_with(['<', '[']);
    assert!(
        table
            .rows
            .iter()
            .all(|row| !row.keys().any(|name| lent(name)))
    );
    assert!(!table.available.iter().any(|field| lent(&field.name)));
    assert_eq!(table.rows.len(), 5);
}
