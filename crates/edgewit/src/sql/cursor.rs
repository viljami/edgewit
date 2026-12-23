//! SQL cursors (ADR 0049): a `SELECT` with `fetch_size` reads its pages from a scroll (ADR 0034), owned by the
//! caller, and `POST /_plugins/_sql/close` frees it.

use std::time::Duration;

use edgewit_core::{
    engine::Engine,
    sql::{
        SqlError,
        cursor::{self, Cursor},
        dsl, format,
        parser::{self, Select, Statement},
        rows::{self, Column},
    },
};
use serde_json::{Value, json};

use crate::{
    contexts::{self, Contexts},
    preference::Only,
    ql::{self, Runner},
    search::scroll,
    security::restrictions::{self, Reader},
};

/// The plugin's `plugins.sql.cursor.keep_alive`.
const KEEP_ALIVE: Duration = Duration::from_secs(60);

/// The first page of `select` (written as `query`), `fetch` rows, from a new scroll owned by `owner`, answered with
/// the cursor to the next page when there may be one. With `LIMIT`, the plugin's `total` is the rows the statement
/// answers in all, not those of the page.
pub(super) fn first(
    (engine, contexts, reader): (&Engine, &Contexts, &Reader),
    owner: Option<String>,
    select: &Select,
    query: &str,
    fetch: u64,
) -> Result<Value, SqlError> {
    let runner = Runner {
        engine,
        reader,
        wrap: SqlError::engine,
    };
    let mappings = ql::merged(&runner.indices(&select.index)?);
    let columns = rows::columns(select, &mappings)?;
    let mut paged = select.clone();
    paged.limit = Some(select.limit.map_or(fetch, |limit| limit.min(fetch)));
    let body = dsl::body(&paged, &mappings)?;
    let (targets, _) = restrictions::targets(engine, reader, &select.index)
        .map_err(|error| runner.error(&error))?;
    restrictions::refuse_unsafe(
        targets.iter().map(|(meta, _)| meta),
        body.to_string().as_bytes(),
    )
    .map_err(|error| runner.error(&error))?;
    let request = runner.request(&body)?;
    let answered = scroll::open(
        engine,
        contexts,
        (owner, reader),
        (&select.index, &Only::default()),
        request,
        KEEP_ALIVE,
    )
    .map_err(|error| runner.error(&error))?;
    let id = answered["_scroll_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let found = answered["hits"]["total"]["value"].as_u64().unwrap_or(0);
    let start = Cursor {
        scroll: id,
        query: query.to_owned(),
        fetch,
        left: select.limit.map(|limit| limit.min(found)),
    };
    let (rows, next) = page(contexts, &start, &columns, &answered);
    let mut answer = format::jdbc(&columns, rows);
    if let Some(total) = start.left {
        answer["total"] = total.into();
    }
    Ok(with_cursor(answer, next.as_ref()))
}

/// The next page of the cursor `text`, for `owner`. A statement with `LIMIT` answers only `datarows`, as the plugin
/// does.
pub(super) fn next(
    (engine, contexts, reader): (&Engine, &Contexts, &Reader),
    owner: Option<&str>,
    text: &str,
) -> Result<Value, SqlError> {
    let cursor = Cursor::decode(text)?;
    let number = scroll_number(&cursor)?;
    if !contexts.belongs_to(number, owner) || contexts.touch(number, None).is_none() {
        return Err(cursor::expired(number));
    }
    let Ok(Statement::Select(select)) = parser::parse(&cursor.query) else {
        return Err(cursor::unsupported());
    };
    let runner = Runner {
        engine,
        reader,
        wrap: SqlError::engine,
    };
    let mappings = ql::merged(&runner.indices(&select.index)?);
    let columns = rows::columns(&select, &mappings)?;
    let answered =
        scroll::fetch(contexts, number, Some(KEEP_ALIVE)).map_err(|error| runner.error(&error))?;
    let (rows, next) = page(contexts, &cursor, &columns, &answered);
    let answer = if cursor.left.is_some() {
        json!({"datarows": rows})
    } else {
        format::jdbc(&columns, rows)
    };
    Ok(with_cursor(answer, next.as_ref()))
}

fn with_cursor(mut answer: Value, next: Option<&Cursor>) -> Value {
    if let Some(next) = next {
        answer["cursor"] = next.encode().into();
    }
    answer
}

/// Frees the cursor `text`, for `owner`: `{"succeeded": true}`.
pub(super) fn close(
    contexts: &Contexts,
    owner: Option<&str>,
    text: &str,
) -> Result<Value, SqlError> {
    let cursor = Cursor::decode(text)?;
    let number = scroll_number(&cursor)?;
    if contexts.belongs_to(number, owner) {
        contexts.remove(number);
    }
    Ok(json!({"succeeded": true}))
}

fn scroll_number(cursor: &Cursor) -> Result<u64, SqlError> {
    contexts::scroll_id(&cursor.scroll).map_err(|_| cursor::unsupported())
}

/// The rows of a scroll page within the cursor's `LIMIT`, and the next cursor; the scroll is freed after the last
/// page.
fn page(
    contexts: &Contexts,
    cursor: &Cursor,
    columns: &[Column],
    answered: &Value,
) -> (Vec<Vec<Value>>, Option<Cursor>) {
    let mut rows: Vec<Vec<Value>> = answered["hits"]["hits"]
        .as_array()
        .map(|hits| {
            hits.iter()
                .map(|hit| rows::row(columns, &hit["_source"]))
                .collect()
        })
        .unwrap_or_default();
    if let Some(left) = cursor.left {
        rows.truncate(usize::try_from(left).unwrap_or(usize::MAX));
    }
    let next = cursor.after(u64::try_from(rows.len()).unwrap_or(u64::MAX));
    if next.is_none()
        && let Ok(number) = contexts::scroll_id(&cursor.scroll)
    {
        contexts.remove(number);
    }
    (rows, next)
}
