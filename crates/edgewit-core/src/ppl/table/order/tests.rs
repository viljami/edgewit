use crate::ppl::table::tests::check;

/// Commands on the five rows and what they show, as OpenSearch 3.10 answers them (ADR 0408 has the exceptions).
const SHOWN: &[(&str, &str)] = &[
    ("fields id | reverse", "id [[1],[2],[3],[4],[5]]"),
    (
        "sort n | reverse | fields id, n",
        "id,n [[5,9],[3,7],[1,5],[4,1],[2,null]]",
    ),
    (
        "sort - n | head 3 | reverse | fields id, n",
        "id,n [[1,5],[3,7],[5,9]]",
    ),
    ("sort n | fields id | reverse", "id [[5],[3],[1],[4],[2]]"),
    ("head 2 | reverse | fields id", "id [[1],[2]]"),
    (
        "stats count() by k | reverse",
        r#"count(),k [[1,null],[2,"blue"],[2,"red"]]"#,
    ),
    (
        "sort n | where id > 1 | reverse | fields id",
        "id [[5],[3],[4],[2]]",
    ),
    (
        "sort n | eval n = 1 | reverse | fields id",
        "id [[5],[3],[1],[4],[2]]",
    ),
    ("sort n, id | dedup k | reverse | fields id", "id [[1],[2]]"),
    ("reverse | reverse | fields id", "id [[1],[2],[3],[4],[5]]"),
    ("sort 2 n | fields id, n", "id,n [[2,null],[4,1]]"),
    (
        "sort 0 n | fields id, n",
        "id,n [[2,null],[4,1],[1,5],[3,7],[5,9]]",
    ),
    (
        "sort -1 n | fields id, n",
        "id,n [[2,null],[4,1],[1,5],[3,7],[5,9]]",
    ),
    ("sort n asc, p desc | fields id", "id [[2],[4],[1],[3],[5]]"),
    ("sort +n, -p | fields id", "id [[2],[4],[1],[3],[5]]"),
    ("sort n d | fields id", "id [[5],[3],[1],[4],[2]]"),
    ("sort n a | fields id", "id [[2],[4],[1],[3],[5]]"),
    ("sort 2 n desc | fields id", "id [[5],[3]]"),
    ("sort auto(n) | fields id", "id [[2],[4],[1],[3],[5]]"),
    ("sort num(k) | fields id", "id [[1],[2],[3],[4],[5]]"),
    ("sort str(n) | fields id", "id [[2],[4],[1],[3],[5]]"),
    (
        "sort ip(k) | fields id",
        "IllegalArgumentException: IP address string 'red' is not valid.",
    ),
    ("sort - str(n), id | fields id", "id [[5],[3],[1],[4],[2]]"),
    (
        "sort k, - id | head 3 | fields id, k",
        r#"id,k [[4,null],[5,"blue"],[2,"blue"]]"#,
    ),
    ("sort num(t) | fields id", "id [[1],[2],[3],[4],[5]]"),
    ("sort - auto(k) | fields id", "id [[1],[3],[2],[5],[4]]"),
    ("sort str(id) desc | fields id", "id [[5],[4],[3],[2],[1]]"),
    ("sort `n` | fields id", "id [[2],[4],[1],[3],[5]]"),
    ("sort - k | reverse | fields id", "id [[4],[2],[5],[1],[3]]"),
    ("sort k | reverse | fields id", "id [[1],[3],[2],[5],[4]]"),
    (
        "sort k desc | head 4 | sort id | reverse | fields id",
        "id [[5],[3],[2],[1]]",
    ),
    (
        "sort id | eventstats count() as c | reverse | fields id",
        "id [[5],[4],[3],[2],[1]]",
    ),
    (
        "sort id | trendline sma(2,n) | reverse | fields id",
        "id [[5],[4],[3],[1]]",
    ),
    (
        "sort - id | trendline sma(2,id) as w | reverse | fields id, w",
        "id,w [[1,1.5],[2,2.5],[3,3.5],[4,4.5],[5,null]]",
    ),
    (
        "sort id | rename id as x | reverse | fields x",
        "x [[5],[4],[3],[2],[1]]",
    ),
    (
        "sort id | addcoltotals | reverse | fields id",
        "id [[15],[1],[2],[3],[4],[5]]",
    ),
    (
        "sort id | fillnull with 0 in id | reverse | fields id",
        "id [[5],[4],[3],[2],[1]]",
    ),
    (
        "stats count() as c by k | sort c | reverse",
        r#"c,k [[2,"blue"],[2,"red"],[1,null]]"#,
    ),
    ("sort id | dedup k | reverse | fields id", "id [[2],[1]]"),
    (
        "rename ts as `@timestamp` | reverse | fields id",
        "id [[5],[4],[3],[2],[1]]",
    ),
    (
        "eval `@timestamp` = id | reverse | fields id",
        "id [[5],[4],[3],[2],[1]]",
    ),
    (
        "reverse | reverse | reverse | fields id",
        "id [[1],[2],[3],[4],[5]]",
    ),
    (
        "head 3 | sort id | reverse | reverse | fields id",
        "id [[1],[2],[3]]",
    ),
    ("sort 2 - n | reverse | fields id", "id [[3],[5]]"),
    ("sort num(o.a) | fields id", "id [[3],[4],[1],[2],[5]]"),
    ("sort 3 k, id | fields id", "id [[4],[2],[5]]"),
    (
        "eval s = cast(id * 6 as string) | sort - num(s) | reverse | fields s",
        r#"s [["6"],["12"],["18"],["24"],["30"]]"#,
    ),
];

#[test]
fn the_rows_in_order() {
    check(SHOWN);
}
