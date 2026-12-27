//! Sorts by a text first: pages of a few hits, which skip the documents that cannot be on them, show what one page of every
//! hit shows.

use super::*;

const DOCS: usize = 300;

/// Two segments, with texts that one, many and no documents have, and some documents with two.
#[fixture]
fn texts() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    let properties = json!({"k": {"type": "keyword"}, "ip": {"type": "ip"}, "n": {"type": "long"}});
    meta.mappings = Mappings::parse(&json!({ "properties": properties })).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for n in 0..DOCS {
        let text = |n: usize| ["a", "a\0", "b", "ba", "é"][n % 5].repeat(1 + n % 3);
        let address = |n: usize| format!("10.0.{}.{}", n % 3, n % 13);
        let source = match n % 7 {
            0 => json!({ "n": n }),
            1 => {
                json!({"n": n, "k": [text(n), text(n * 11 + 2)], "ip": [address(n), address(n * 5 + 1)]})
            }
            2 => json!({"n": n, "k": format!("c{n}"), "ip": address(n)}),
            _ => json!({"n": n, "k": text(n * n), "ip": address(n * n)}),
        };
        items.put(&n.to_string(), &source);
        if n == 200 {
            items.engine.refresh("items").unwrap();
        }
    }
    items.engine.refresh("items").unwrap();
    items
}

#[rstest]
fn pages_are_parts_of_the_whole(
    texts: Items,
    #[values("k", "ip")] field: &str,
    #[values("asc", "desc")] order: &str,
    #[values("min", "max")] mode: &str,
    #[values("_first", "_last")] missing: &str,
    #[values(false, true)] alone: bool,
) {
    let entry = json!({ field: {"order": order, "mode": mode, "missing": missing} });
    let sort = if alone {
        json!([entry])
    } else {
        json!([entry, {"n": "desc"}])
    };
    let whole = json!({"size": DOCS, "sort": &sort});
    let whole = texts.search(&whole).unwrap().hits;
    assert_eq!(whole.len(), DOCS);
    for from in [0, 3, 40, 70, 140] {
        let body = json!({"from": from, "size": 5, "sort": &sort, "track_total_hits": true});
        let page = texts.search(&body).unwrap();
        assert_eq!(page.hits, whole[from..from + 5], "{body}");
        assert_eq!(page.total, Some((300, true)));
    }
    for last in [0, 9, 50, 120, 250, 299] {
        let after = &whole[last]["sort"];
        // Alone, a text leaves out all that are equal to it.
        let next = whole
            .iter()
            .skip(last)
            .position(|hit| hit["sort"] != *after);
        let next = next.map_or(DOCS, |more| last + more);
        let body = json!({"size": 4, "sort": &sort, "search_after": after});
        let page = texts.search(&body).unwrap();
        assert_eq!(page.hits, whole[next..DOCS.min(next + 4)], "{body}");
    }
}
