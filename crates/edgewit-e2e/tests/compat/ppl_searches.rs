//! PPL's commands that read several searches, as OpenSearch 3.10.1's SQL plugin answers them. ADR 0409 has what it answers
//! otherwise.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/commands/index/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    cluster_settings,
    index::{delete_index_quietly, unique_name},
    ppl_rows::{names, put_docs, put_rows},
    sql_full_text::line,
    sql_functions::ppl,
};

/// Rows below and beside each other, in their order.
const TOGETHER: &[&str] = &[
    "source=rows | fields id, k | append [source=colors | fields id, k]",
    "source=rows | fields id, k | append [source=colors | fields id, hex]",
    "source=rows | fields id, k | append [ | fields id, hex]",
    "source=rows | fields id, k | append [ ]",
    "source=rows | fields id, k | append [source=colors]",
    "source=rows | fields id, k | append [source=numbers | fields id, k]",
    "source=rows | fields id, k | append [source=numbers | fields k]",
    "source=rows | fields id, n | append [source=colors | fields w | rename w as n]",
    "source=rows | fields id, n | append [source=colors | fields zz]",
    "source=rows | fields id, n | append [source=colors | where id > 99 | fields n]",
    "source=rows | stats count() as c by k | append [source=colors | stats sum(n) as s by k]",
    "source=rows | stats count() as c by k | append [source=colors | stats count() as c]",
    "source=rows | fields id | append [source=colors | fields id | append [source=numbers | fields id]]",
    "source=rows | sort - id | fields id | append [source=colors | sort - id | fields id] | head 7",
    "source=rows | fields id | append [source=colors | fields id] | where id < 3",
    "source=rows | fields id | append [source=colors | fields id] | stats count() by id",
    "source=rows | append [source=colors] | head 6",
    "source=rows | fields id, k | appendpipe [stats count() as c by k]",
    "source=rows | fields id, k | appendpipe [stats sum(id) as id]",
    "source=rows | fields id, k | appendpipe [where id > 3]",
    "source=rows | fields id, k | appendpipe [stats count() as c | appendpipe [eval c = c + 1]]",
    "source=rows | fields id, k | appendpipe [append [source=colors | fields id]]",
    "source=rows | fields id, k | appendcol [fields n]",
    "source=rows | fields id, k | appendcol [stats count() by k]",
    "source=rows | fields id, k | appendcol [stats count() as c by k]",
    "source=rows | fields id, k | appendcol [stats count() as c by k | fields c]",
    "source=rows | fields id, k | appendcol override=true [stats count() as c by k]",
    "source=rows | fields id, k | appendcol override=false [fields k]",
    "source=rows | fields id, k | appendcol override=true [fields k | head 2]",
    "source=rows | stats count() as c by k | appendcol [stats avg(n) as a by k]",
    "source=rows | stats count() as c by k | appendcol [stats avg(n) as a by k | fields a]",
    "source=rows | head 2 | fields id | appendcol [fields n]",
    "source=rows | where id > 3 | fields id | appendcol [fields n]",
    "source=rows | fields id | appendcol [where n > 5 | fields n]",
    "source=rows | fields id | appendcol [fields zz]",
    "source=rows | fields id | appendcol override=true [fields id | sort - id]",
    "source=rows | fields id | sort - id | appendcol [sort - n | fields n]",
    "| multisearch [source=rows | fields id] [source=colors | fields id]",
    "| multisearch [search source=rows | fields id, k] [source=colors | fields id, hex]",
    "| multisearch [source=rows | fields id]",
    "| multisearch [source=first] [source=second]",
    "| multisearch [source=first] [source=second] | head 2",
    "| multisearch [source=first] [source=second] | stats count() as c",
    "| multisearch [source=first | fields v] [source=second | fields v]",
    "| multisearch [source=rows | fields id, k] [source=numbers | fields id, k]",
    "multisearch [source=rows | fields id] [source=colors | fields id]",
    "source=rows | fields id | union [source=colors | fields id]",
    "source=rows | fields id | union colors",
    "source=rows | fields id | union colors, numbers",
    "source=rows | fields id | union [source=colors | fields id], [source=numbers | fields id]",
    "source=rows | fields id | union [source=colors | fields id] [source=numbers | fields id]",
    "source=rows | fields id | union maxout=6 [source=colors | fields id]",
    "source=rows | fields id | union maxout=0 [source=colors | fields id]",
    "source=rows | fields id, k | union [source=numbers | fields id, k]",
    "source=rows | fields id | union [source=colors | fields hex]",
    "union colors, numbers",
    "| union colors, numbers",
    "| union [source=colors | fields id], [source=numbers | fields id]",
    "| union colors",
    "| union first, second",
    "source=rows | fields id | union zz",
    "source=rows id > 3 | fields id | appendcol [fields n]",
    "source=rows as a | fields a.id",
    "source=rows | fields rows.id",
    "source=rows as a | where a.id > 3 | stats sum(a.n) by a.k",
    "source=rows | fields id, ts | append [source=colors | rename k as ts | fields ts]",
    "source=rows | fields id | union [source=rows | fields ts | rename ts as id]",
    "source=rows | fields b | union [source=rows | fields n | rename n as b]",
    "source=rows | fields b | union [source=colors | fields k | rename k as b]",
    "source=rows | fields p | union [source=colors | fields k | rename k as p]",
    "source=rows | fields n | union [source=rows | fields id | rename id as n]",
    "source=rows | fields id | union [source=colors | eval id = null | fields id]",
    "source=rows | fields id | append [source=colors | eval id = null | fields id]",
    "source=rows | fields id, k | appendpipe [ | stats count()]",
    "source=rows | head 1 | fields id | appendcol [stats count() as id]",
    "source=rows | head 1 | fields id | appendcol override=true [stats count() as id]",
    "| union colors [source=numbers]",
    "| union maxout=2 colors, numbers",
    "| multisearch [source=first] [source=second] | reverse",
    "source=rows | fields id | append [source=colors | fields id] | reverse",
    "source=rows | sort id | fields id | append [source=colors | fields id] | reverse",
];

/// Rows that meet, in any order.
const JOINS: &[&str] = &[
    "source=rows | sort - id | fields id | append [source=colors | sort - id | fields id] | reverse",
    "source=rows | fields id, k | join k colors",
    "source=rows | fields id, k | join on k colors",
    "source=rows | join k [source=colors | fields k, hex] | fields id, k, hex",
    "source=rows | fields id, k, n | join left=l right=r on l.k = r.k colors",
    "source=rows | fields id, k, n | join left=l right=r on l.k = r.k colors | fields id, r.n, n",
    "source=rows | fields id, k, n | join left=l, right=r on l.k = r.k colors",
    "source=rows | fields id, k, n | left join left=l right=r on l.k = r.k colors",
    "source=rows | fields id, k, n | left outer join left=l right=r on l.k = r.k colors",
    "source=rows | fields id, k, n | left semi join left=l right=r on l.k = r.k colors",
    "source=rows | fields id, k, n | semi join left=l right=r on l.k = r.k colors",
    "source=rows | fields id, k, n | left anti join left=l right=r on l.k = r.k colors",
    "source=rows | fields id, k, n | inner join left=l right=r on l.id = r.id colors",
    "source=rows | fields id, k, n | join left=l right=r on l.id < r.id colors",
    "source=rows | fields id, k, n | join left=l right=r on l.id = r.id and l.k = r.k colors",
    "source=rows | fields id, k, n | join on id colors",
    "source=rows | fields id, k, n | join id colors",
    "source=rows | fields id, k, n | join overwrite=false id colors",
    "source=rows | fields id, k, n | join overwrite=true id colors",
    "source=rows | fields id, k, n | join type=left id colors",
    "source=rows | fields id, k, n | join type=left overwrite=false k colors",
    "source=rows | fields id, k, n | join type=left max=0 k colors",
    "source=rows | fields id, k, n | join type=left max=1 k colors",
    "source=rows | fields id, k, n | join type=left max=2 overwrite=false k colors",
    "source=rows | fields id, k, n | join type=outer k colors",
    "source=rows | fields id, k, n | join type=semi k colors",
    "source=rows | fields id, k, n | join type=anti k colors",
    "source=rows | fields id, k, n | join id, k colors",
    "source=rows | fields id, k, n | join colors",
    "source=rows | fields id, k, n | join max=0 [source=colors | fields id, w]",
    "source=rows | fields id, k | left join on rows.k = colors.k colors",
    "source=rows | fields id, k | left join on rows.k = c.k colors as c",
    "source=rows as a | fields id, k | join on a.k = b.k [source=colors | where id = 1] as b",
    "source=rows | fields id, k | join left=l right=r where l.k = r.k colors",
    "source=rows | fields id, k | join left=l right=r on l.k = r.k [source=colors | fields k, hex | head 1] | stats count() by r.hex",
    "source=rows | fields id, k | join left=l right=r on l.k = r.k colors | join left=l right=r on l.id = r.id numbers",
    "source=rows | fields k | join left=l right=r on l.k = r.k numbers",
    "source=rows | fields id, k | left join left=l right=r on l.k = r.k colors | where isnull(hex)",
    "source=rows | fields id, k | left join left=l right=r on l.k = r.k colors | where r.id = 1 | fields l.k",
    "source=rows | fields id, k | left join left=l right=r on l.k = r.k colors | sort - r.n | fields r.n",
    "source=rows | fields id, k | join max=0 left=l right=r on l.k = r.k colors",
    "source=rows | join max=0 left=l right=r on l.k = r.k colors | fields - ts",
    "source=rows | join type=left k colors | fields id, k, n, hex, p, w, o",
    "source=rows | fields id, k | join k [source=colors | stats max(n) as m by k]",
    "source=rows | fields id, k | join left=l right=r on l.k = r.k colors | stats sum(l.id), sum(r.id) by l.k",
    "source=rows | fields id, k | join left=l right=r on l.k = r.k colors | eval z = l.id + r.id, y = r.w | fields z, y",
    "source=rows | fields id, k | join left=l right=r on l.k = r.k colors | rename r.id as rid | fields rid, l.id",
    "source=rows | fields id, k | join left=l right=r on l.k = r.k colors | sort - r.id, l.id | fields id, r.id",
    "source=rows | fields id, k | join left=l right=r on l.k = r.k colors | dedup r.id | fields r.id",
    "source=rows | fields id, k | join left=l right=r on l.k = r.k and l.id = 1 colors",
    "source=rows | fields id, k | left join left=l right=r on l.k = r.k and l.id = 1 colors",
    "source=rows | fields id, k | left join left=l right=r on l.k = r.k and r.id = 1 colors",
    "source=rows | fields id, k | join left=l right=r on upper(l.k) = upper(r.k) colors",
    "source=rows | fields id, k | join left=l right=r on l.k = r.k or l.id = r.id colors",
    "source=rows | fields id, k | join max=1 left=l right=r on l.k = r.k colors",
    "source=rows | fields id, k | join type=left left=l right=r on l.k = r.k colors",
    "source=rows | fields id, k | join left=l on l.k = colors.k colors",
    "source=rows | fields id, k | join right=r on rows.k = r.k colors",
    "source=rows | fields id, k | join on hex = 'f00' colors",
    "source=rows | join k colors | fields o.a, k",
    "source=rows | fields id | join [source=colors | fields hex]",
    "source=rows | sort id | fields id, k | join k [source=colors | fields k, hex] | reverse",
    "source=rows | join id colors | head 1",
    "source=rows | join id [source=rows]",
    "source=rows | fields id, k | outer join left=l right=r on l.k = r.k colors",
    "source=rows | fields id, k | anti join left=l right=r on l.k = r.k colors",
    "source=rows | fields id, k | join overwrite=false left=l right=r on l.k = r.k colors",
];

/// Columns of another index, the rows in any order.
const LOOKUPS: &[&str] = &[
    "source=rows | fields id, k | lookup colors k",
    "source=rows | fields id, k, n | lookup colors k",
    "source=rows | fields id, k, n | lookup colors k replace n",
    "source=rows | fields id, k, n | lookup colors k append n",
    "source=rows | fields id, k, n | lookup colors k output n",
    "source=rows | fields id, k, n | lookup colors k replace hex",
    "source=rows | fields id, k, n | lookup colors k replace hex as color",
    "source=rows | fields id, k, n | lookup colors k replace hex as k",
    "source=rows | fields id, k, n | lookup colors k append hex as k",
    "source=rows | fields id, k, n | lookup colors k replace hex, w as weight",
    "source=rows | fields id, k, n | lookup colors id",
    "source=rows | fields id, k, n | lookup colors id, k",
    "source=rows | fields id, k, n | lookup colors id replace k",
    "source=rows | fields id, k, n | lookup colors id append k",
    "source=rows | fields id, k, n | lookup colors id append n",
    "source=rows | fields id, k, n | lookup colors id as n",
    "source=rows | fields id, k, n | lookup colors id as n replace hex",
    "source=rows | fields n, k | lookup colors id as n replace hex",
    "source=rows | fields id, k, n | lookup numbers id replace k",
    "source=rows | fields id, k, n | lookup numbers id append z as k",
    "source=rows | lookup colors k replace hex | fields id, hex, o, p",
    "source=rows | fields id, k | lookup colors k | where hex = 'f00'",
    "source=rows | fields id, k | lookup colors k | stats count() by hex",
    "source=rows | fields id, k | lookup colors id replace _id",
    "source=rows | fields id, k | lookup colors k as k replace hex",
    "source=rows | fields id, o.c | lookup second u as o.c replace v",
    "source=rows | sort - id | fields id, k | lookup colors id replace w",
    "source=rows | fields id | lookup colors id replace hex, hex as h2",
    "source=rows | fields id, k | lookup colors k, id as id replace n",
    "source=rows | lookup colors k | head 2",
    "source=rows | lookup colors id",
    "source=rows | fields id, k | lookup colors k replace hex as id",
    "source=rows | fields id, k, n | lookup colors k append hex, n, w as id",
    "source=rows | fields id, k, n | lookup colors k append n, hex as k",
    "source=rows | fields id, k, n | lookup colors k append id",
];

/// Joins and lookups that cannot be.
const REFUSED: &[&str] = &[
    "source=rows | fields id, k, n | right join left=l right=r on l.k = r.k colors",
    "source=rows | fields id, k, n | full join left=l right=r on l.k = r.k colors",
    "source=rows | fields id, k | cross join left=l right=r on true colors",
    "source=rows | fields id, k, n | join type=full k colors",
    "source=rows | fields id, k, n | join type=right k colors",
    "source=rows | fields id, k, n | join type=cross k colors",
    "source=rows | fields id, k, n | join max=-1 k colors",
    "source=rows | fields id, k, n | join zz colors",
    "source=rows | fields id, k, n | join left=l right=r on l.zz = r.k colors",
    "source=rows | fields id, k, n | join left=l right=r on l.k = r.zz colors",
    "source=rows | fields id, k, n | join left=l right=r on x.k = r.k colors",
    "source=rows | fields id, k, n | join on k = hex colors",
    "source=rows | fields id, k | join on k = hex colors",
    "source=rows | fields id, k | join on id = w colors",
    "source=rows | fields id, k | join k colors | fields _id, id",
    "source=rows | fields id, k, n | lookup colors zz",
    "source=rows | fields id, k, n | lookup colors hex",
    "source=rows | fields id, k | left join type=inner left=l right=r on l.k = r.k colors",
    "source=rows | fields id, k | join on k = 'red' colors",
    "source=rows | fields id, k | join k, zz colors",
    "source=rows | fields id, k | join k hex colors",
    "source=rows | fields id, k | join k [source=colors | fields hex]",
];

/// The indices that the queries name.
const INDICES: &[&str] = &["rows", "colors", "numbers", "first", "second"];

/// `query` on the indices whose names start with `prefix`.
fn on(query: &str, prefix: &str) -> String {
    let mut asked = String::new();
    for part in query.split_inclusive(|letter: char| !letter.is_alphanumeric()) {
        let word = part.trim_end_matches(|letter: char| !letter.is_alphanumeric());
        if INDICES.contains(&word) {
            asked.push_str(prefix);
        }
        asked.push_str(part);
    }
    asked
}

/// The rows, colors for some of them, numbers whose `k` is of another type, and events of two indices.
async fn put_all(prefix: &str) {
    let of = |properties: Value| json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": properties}});
    put_rows(&format!("{prefix}rows")).await;
    let colors = of(
        json!({"k": {"type": "keyword"}, "hex": {"type": "keyword"}, "n": {"type": "long"},
                             "id": {"type": "integer"}, "w": {"type": "double"}}),
    );
    let docs = [
        json!({"k": "red", "hex": "f00", "n": 100, "id": 1, "w": 1.5}),
        json!({"k": "red", "hex": "e00", "n": 101, "id": 2}),
        json!({"k": "green", "hex": "0f0", "n": 102, "id": 3, "w": 2.5}),
        json!({"hex": "000", "n": 1, "id": 4}),
    ];
    put_docs(&format!("{prefix}colors"), &colors, &docs).await;
    let numbers =
        of(json!({"k": {"type": "long"}, "z": {"type": "keyword"}, "id": {"type": "integer"}}));
    let docs = [
        json!({"k": 7, "z": "a", "id": 1}),
        json!({"k": 8, "z": "b", "id": 9}),
    ];
    put_docs(&format!("{prefix}numbers"), &numbers, &docs).await;
    let first = of(json!({"@timestamp": {"type": "date"}, "v": {"type": "long"}}));
    let docs = [
        json!({"@timestamp": "2024-01-01T10:00:00Z", "v": 1}),
        json!({"@timestamp": "2024-01-03T10:00:00Z", "v": 3}),
    ];
    put_docs(&format!("{prefix}first"), &first, &docs).await;
    let second = of(
        json!({"@timestamp": {"type": "date"}, "v": {"type": "long"}, "u": {"type": "keyword"}}),
    );
    let docs = [
        json!({"@timestamp": "2024-01-02T10:00:00Z", "v": 2, "u": "x"}),
        json!({"v": 4, "u": "y"}),
    ];
    put_docs(&format!("{prefix}second"), &second, &docs).await;
}

#[rstest]
#[case::together("ppl_puts_rows_together", true, TOGETHER)]
#[case::joins("ppl_joins_rows", false, JOINS)]
#[case::lookups("ppl_looks_up_columns", false, LOOKUPS)]
#[case::refused("ppl_refuses_joins", false, REFUSED)]
#[tokio::test]
async fn commands_on_several_searches(
    #[case] name: &str,
    #[case] is_ordered: bool,
    #[case] queries: &[&str],
) {
    // No `-`, which PPL reads as a minus in a name with its index before it.
    let prefix = format!("{}_", unique_name("ppl-searches").replace('-', "_"));
    put_all(&prefix).await;
    // Another test allows the joins that are refused.
    let settings = cluster_settings::lock().await;
    let mut answers = Vec::new();
    for query in queries {
        let mut answer = ppl(&on(query, &prefix)).await;
        if !is_ordered && let Some(rows) = answer.1["datarows"].as_array_mut() {
            rows.sort_by_key(Value::to_string);
        }
        answers.push(format!(
            "{query}\n    {}\n    {}",
            names(&answer.1),
            line(&answer)
        ));
    }
    drop(settings);
    for index in INDICES {
        delete_index_quietly(&format!("{prefix}{index}")).await;
    }

    insta::assert_snapshot!(name, answers.join("\n").replace(&prefix, ""));
}
