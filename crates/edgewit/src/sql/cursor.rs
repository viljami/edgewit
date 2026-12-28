//! SQL cursors (ADR 0049): a `SELECT` with `fetch_size` reads its pages from a scroll (ADR 0034), owned by the
//! caller, and `POST /_plugins/_sql/close` frees it.

use edgewit_core::sql::{
    SqlError,
    cursor::{self, Cursor},
    dsl,
    expression::{Context, Dialect},
    format,
    parser::{self, Select, Statement},
    rows::{self, Column},
};
use serde_json::{Value, json};

use std::{
    borrow::Cow,
    sync::{PoisonError, RwLock},
};

use crate::{
    contexts,
    preference::Preference,
    ql::{self, Runner},
    search::scroll::{self, Holders, freed_parts, page_of},
};

/// How long a cursor lives after each page: `plugins.sql.cursor.keep_alive`.
static KEEP_ALIVE: RwLock<Cow<'static, str>> = RwLock::new(Cow::Borrowed("1m"));

/// Sets how long, as the setting says it.
pub(crate) fn set_keep_alive(text: String) {
    *KEEP_ALIVE.write().unwrap_or_else(PoisonError::into_inner) = text.into();
}

fn keep_alive() -> Cow<'static, str> {
    let kept = KEEP_ALIVE.read();
    kept.unwrap_or_else(PoisonError::into_inner).clone()
}

/// The first page of `select` (written as `query`), `fetch` rows, from a new scroll owned by `owner`, answered with
/// the cursor to the next page when there may be one. With `LIMIT`, the plugin's `total` is the rows the statement
/// answers in all, not those of the page.
pub(super) async fn first(
    runner: &Runner<'_>,
    select: &Select,
    (query, fetch): (&str, u64),
) -> Result<Value, SqlError> {
    let mappings = ql::merged(&runner.indices(&select.index)?);
    let columns = rows::columns(select, &mappings)?;
    let mut paged = select.clone();
    paged.limit = Some(select.limit.map_or(fetch, |limit| limit.min(fetch)));
    let context = Context::new(Dialect::Sql);
    let search = dsl::search(&paged, &mappings, &context)?;
    if !search.is_whole() {
        // Its rows are known once the hits are gone through, so they come at once.
        let sources = runner.sources(select, &mappings, &context).await?;
        let rows = sources
            .iter()
            .map(|source| rows::row(&columns, source, &context))
            .collect::<Result<_, _>>()?;
        return Ok(format::jdbc(&columns, rows));
    }
    let mut body = search.body;
    // A scroll counts all it finds, and `LIMIT` may ask for more than a search counts otherwise.
    body["track_total_hits"] = true.into();
    let request = runner.request(&body)?;
    let keep = keep_alive();
    let opened = scroll::start(
        runner.held.clone(),
        (runner.owner.clone(), runner.reader.clone()),
        (select.index.clone(), body.to_string().into()),
        request,
        (&keep, Preference::default()),
    );
    let answered = match opened.await {
        Ok(answered) => answered,
        Err(response) => return Err(runner.answered(response).await),
    };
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
    let (rows, next) = page(&runner.held, &start, &columns, &answered).await?;
    let mut answer = format::jdbc(&columns, rows);
    if let Some(total) = start.left {
        answer["total"] = total.into();
    }
    Ok(with_cursor(answer, next.as_ref()))
}

/// The next page of the cursor `text`, for `owner`. A statement with `LIMIT` answers only `datarows`, as the plugin
/// does.
pub(super) async fn next(runner: &Runner<'_>, text: &str) -> Result<Value, SqlError> {
    let held = &runner.held;
    let cursor = Cursor::decode(text)?;
    let number = scroll_number(&cursor)?;
    if !held.contexts.belongs_to(number, runner.owner.as_deref())
        || held.contexts.touch(number, None).is_none()
    {
        return Err(cursor::expired(number));
    }
    let Ok(Statement::Select(select)) = parser::parse(&cursor.query) else {
        return Err(cursor::unsupported());
    };
    let mappings = ql::merged(&runner.indices(&select.index)?);
    let columns = rows::columns(&select, &mappings)?;
    let keep = crate::params::duration(&keep_alive());
    let answered = match page_of(held, number, keep).await {
        Ok(answered) => answered,
        Err(response) => return Err(runner.answered(response).await),
    };
    let (rows, next) = page(held, &cursor, &columns, &answered).await?;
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
pub(super) async fn close(
    held: &Holders,
    owner: Option<&str>,
    text: &str,
) -> Result<Value, SqlError> {
    let cursor = Cursor::decode(text)?;
    let number = scroll_number(&cursor)?;
    if held.contexts.belongs_to(number, owner) {
        free(held, number).await;
    }
    Ok(json!({"succeeded": true}))
}

async fn free(held: &Holders, number: u64) {
    if let Some(context) = held.contexts.remove(number) {
        freed_parts((&held.engine, held.cluster.as_ref()), &context).await;
    }
}

fn scroll_number(cursor: &Cursor) -> Result<u64, SqlError> {
    contexts::scroll_id(&cursor.scroll).map_err(|_| cursor::unsupported())
}

/// The rows of a scroll page within the cursor's `LIMIT`, and the next cursor; the scroll is freed after the last
/// page.
async fn page(
    held: &Holders,
    cursor: &Cursor,
    columns: &[Column],
    answered: &Value,
) -> Result<(Vec<Vec<Value>>, Option<Cursor>), SqlError> {
    let context = Context::new(Dialect::Sql);
    let hits = answered["hits"]["hits"].as_array();
    let mut rows = hits
        .into_iter()
        .flatten()
        .map(|hit| rows::row(columns, &ql::source(hit), &context))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(left) = cursor.left {
        rows.truncate(usize::try_from(left).unwrap_or(usize::MAX));
    }
    let next = cursor.after(u64::try_from(rows.len()).unwrap_or(u64::MAX));
    if next.is_none()
        && let Ok(number) = contexts::scroll_id(&cursor.scroll)
    {
        free(held, number).await;
    }
    Ok((rows, next))
}
