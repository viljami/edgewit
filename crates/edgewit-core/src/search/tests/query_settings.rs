//! Searches on an index whose settings say how they are read (ADR 0287), with what OpenSearch 3.10.1 finds or its
//! error. The compat test `query_settings` holds OpenSearch and Edgewit against the same list.

use serde::Deserialize;

use super::*;
use crate::{error::told::told, settings::IndexSettings};

#[derive(Deserialize)]
struct List {
    mappings: Value,
    document: Value,
    groups: Vec<Group>,
}

#[derive(Deserialize)]
struct Group {
    settings: Value,
    /// A body, and what it finds or its error.
    searches: Vec<(String, String)>,
}

/// What `body` finds, or the error of the shard.
fn said(items: &Items, body: &str) -> String {
    let body = serde_json::from_str(body).unwrap();
    match items.search(&body) {
        Ok(result) => format!("finds {}", result.total.unwrap().0),
        Err(error) => {
            let cause = error
                .detail
                .as_ref()
                .and_then(|detail| detail.cause.as_ref());
            told(cause.map_or(&error, |cause| cause))
        }
    }
}

#[test]
fn searches_go_by_the_settings() {
    let list: List = serde_json::from_str(include_str!("query_settings.json")).unwrap();
    let mut others = Vec::new();
    for Group { settings, searches } in list.groups {
        let dir = tempfile::tempdir().unwrap();
        let engine = open(dir.path());
        let mut meta = IndexMeta::new("items").unwrap();
        meta.mappings = Mappings::parse(&list.mappings).unwrap();
        meta.settings = IndexSettings::parse(&settings).unwrap();
        engine.catalog().create(meta).unwrap();
        let items = Items { dir, engine };
        items.put("1", &list.document);
        items.engine.refresh("items").unwrap();
        for (body, expected) in searches {
            let said = said(&items, &body);
            if said != expected {
                others.push(format!("{settings} {body}\n  {expected}\n  {said}"));
            }
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}
