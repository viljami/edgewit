//! The full-text functions of SQL and PPL, `_score` and `highlight`, as OpenSearch 3.10.1's SQL plugin answers them. ADR 0407
//! has what it answers otherwise.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/full-text/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    sql::sql,
    sql_functions::ppl,
};

/// Statements that find documents.
const FOUND: &[&str] = &[
    "SELECT id FROM docs WHERE match(t, 'quick fox')",
    "SELECT id FROM docs WHERE match(t, 'quick fox', operator='and')",
    r#"SELECT id FROM docs WHERE match(`t`, "quik", fuzziness='AUTO')"#,
    "SELECT id FROM docs WHERE match('t', 'quick')",
    "SELECT id FROM docs WHERE t = match_query('quick')",
    "SELECT id FROM docs WHERE matchquery(t, 'quick')",
    "SELECT id FROM docs WHERE match_query(t, 'quick')",
    "SELECT id FROM docs WHERE match_phrase(t, 'quick brown')",
    "SELECT id FROM docs WHERE matchphrase(t, 'quick fox', slop=1)",
    "SELECT id FROM docs WHERE match_phrase_prefix(t, 'quick br')",
    "SELECT id FROM docs WHERE match_bool_prefix(t, 'quick br')",
    "SELECT id FROM docs WHERE multi_match([t, u], 'red quick')",
    r#"SELECT id FROM docs WHERE multi_match(['t' ^ 2, "u" 3.5], 'red', type='phrase')"#,
    "SELECT id FROM docs WHERE multimatch(['t'], 'fox')",
    "SELECT id FROM docs WHERE multi_match(query='red', fields='t,u')",
    "SELECT id FROM docs WHERE simple_query_string([t, u], 'fox -red')",
    "SELECT id FROM docs WHERE simple_query_string(['*'], 'fox | apple', default_operator='and')",
    "SELECT id FROM docs WHERE query_string([t], 'quick AND fox')",
    "SELECT id FROM docs WHERE query_string(['t', 'u' ^ 2], 'quick OR sky')",
    "SELECT id FROM docs WHERE query('t:quick AND u:red')",
    "SELECT id FROM docs WHERE wildcard_query(k, 'a%')",
    "SELECT id FROM docs WHERE wildcardquery(k, 'a_b')",
    r"SELECT id FROM docs WHERE wildcard_query(k, 'a\_b')",
    "SELECT id FROM docs WHERE wildcard_query(k, 'a*')",
    "SELECT id FROM docs WHERE k = wildcard_query('a*')",
    "SELECT id FROM docs WHERE NOT match(t, 'quick')",
    "SELECT id FROM docs WHERE match(t, 'quick') AND id > 1",
    "SELECT id FROM docs WHERE match(t, 'quick') OR upper(k) = 'XYZ'",
    "SELECT id FROM docs WHERE match(t, 'quick') AND upper(k) = 'AXB'",
    "SELECT id FROM docs WHERE match(id, 3)",
    "SELECT id FROM docs WHERE multi_match([zz], 'quick')",
    "SELECT id FROM docs WHERE multi_match([], 'quick')",
    "SELECT id FROM docs WHERE simple_query_string([t], 'quick', flags='NONE|OR')",
    "SELECT id FROM docs WHERE score_query(match(t, 'fox'))",
    "SELECT count(*) FROM docs WHERE match(t, 'fox')",
    "SELECT k, count(*) FROM docs WHERE match(t, 'fox') GROUP BY k",
    "SELECT id FROM docs WHERE match(t, 5)",
    "SELECT id FROM docs WHERE t = match_phrase('brown fox')",
    "SELECT id FROM docs WHERE t = matchquery('brown fox')",
    "SELECT id FROM docs WHERE t = wildcardquery('f*')",
    "SELECT id FROM docs WHERE t = multi_match('fox')",
    "SELECT id FROM docs WHERE multimatchquery(query='fox red', fields='t')",
    "SELECT id FROM docs WHERE multi_match('fox')",
    "SELECT id FROM docs WHERE simple_query_string([zz], 'fox')",
    "SELECT id FROM docs WHERE query_string([zz], 'fox')",
    "SELECT count(*) FILTER(WHERE match(t, 'fox')) FROM docs",
    "SELECT id FROM docs WHERE multi_match([t], 'quick', type='PHRASE')",
    "SELECT id FROM docs WHERE NOT match(t, 'quick') AND NOT match(u, 'red')",
    "SELECT id FROM docs WHERE wildcard_query(k, 'A%', case_insensitive=true)",
    "SELECT id FROM docs WHERE wildcard_query(t, 'qui%')",
    "SELECT id FROM docs WHERE match(t, 'quick', lenient=true, boost=2, max_expansions=3)",
    "SELECT id FROM docs WHERE match(t, true)",
    "SELECT id FROM docs WHERE match(d, '2024-01-01')",
    "SELECT id FROM docs WHERE match(t, 'the', zero_terms_query='all')",
    "SELECT id FROM docs WHERE match(t, 'the', zero_terms_query='null')",
    "SELECT id FROM docs WHERE match(t, 'fox', OPERATOR='and')",
    "SELECT id FROM docs WHERE Match_Phrase(t, 'brown fox')",
    "SELECT count(*) FROM docs WHERE match(t, 'fox') OR upper(k) = 'AXB'",
    "SELECT k, count(*) FILTER(WHERE match(t, 'fox') OR upper(k) = 'AXB') c FROM docs GROUP BY k",
    "SELECT id FROM docs WHERE match(t, 'fox') LIMIT 1",
];

/// Statements that read or order by the score.
const SCORES: &[&str] = &[
    "SELECT id, _score FROM docs WHERE match(t, 'fox') ORDER BY _score DESC",
    "SELECT id, _score FROM docs WHERE score(match(t, 'fox'), 2) ORDER BY _score",
    "SELECT id, _score FROM docs WHERE scorequery(match(t, 'fox'), 2.5)",
    "SELECT _score FROM docs",
    "SELECT id FROM docs ORDER BY _score",
    "SELECT id FROM docs WHERE _score > 0.35 AND match(t, 'fox')",
    "SELECT id, _score+1 FROM docs WHERE match(t, 'fox')",
    "SELECT id, _score FROM docs WHERE score(match(t, 'fox'), 2) AND id > 1 ORDER BY _score",
    "SELECT id, _score FROM docs WHERE match(t, 'fox') AND id > 0 ORDER BY _score DESC",
    "SELECT id, _score FROM docs WHERE score(match(t, 'fox', boost=3), 2)",
    "SELECT id, _score FROM docs WHERE match(t, 'fox', boost=3) ORDER BY _score",
    "SELECT id, _score FROM docs WHERE id > 1 ORDER BY _score",
    "SELECT id, _score FROM docs ORDER BY _score DESC, id DESC",
    "SELECT id, _score s FROM docs WHERE match(t, 'fox') ORDER BY s DESC",
    "SELECT id, _score FROM docs WHERE score(match(t, 'fox'), 2) OR match(u, 'red')",
];

/// Statements that show what was found.
const HIGHLIGHTS: &[&str] = &[
    "SELECT id, highlight(t) FROM docs WHERE match(t, 'fox')",
    "SELECT highlight('*') FROM docs WHERE multi_match([t,u], 'fox red')",
    "SELECT highlight(t, pre_tags='<b>', post_tags='</b>') h FROM docs WHERE match(t, 'fox')",
    "SELECT highlight(t) FROM docs",
    "SELECT highlight('t*') FROM docs WHERE match(t, 'fox')",
    "SELECT highlight(t), highlight(u) FROM docs WHERE multi_match([t,u], 'fox red')",
];

/// Statements that are refused, or that the plugin fails on.
const REFUSED: &[&str] = &[
    "SELECT id, match(t, 'quick') FROM docs",
    "SELECT id FROM docs WHERE match(t, 'quick', operator='and', operator='or')",
    "SELECT id FROM docs WHERE match(t, 'quick', operator='xx')",
    "SELECT id FROM docs WHERE match(t, 'quick', boost='a')",
    "SELECT id FROM docs WHERE match(t, 'quick', lenient='a')",
    "SELECT id FROM docs WHERE match(t, 'quick', max_expansions='a')",
    "SELECT id FROM docs WHERE match(t, 'quick', zero_terms_query='a')",
    "SELECT id FROM docs WHERE match(t, 'quick', fuzzy_rewrite='a')",
    "SELECT id FROM docs WHERE match(zz, 'quick')",
    "SELECT id FROM docs WHERE match_phrase(t, 'quick', operator='and')",
    "SELECT id FROM docs WHERE query('t:quick', default_field='u')",
    "SELECT id FROM docs WHERE query_string([t], 'quick', time_zone='x/y')",
    "SELECT id FROM docs WHERE simple_query_string([t], 'quick', flags='x')",
    "SELECT count(*) FROM docs GROUP BY k HAVING match(k, 'a')",
    "SELECT id FROM docs ORDER BY match(t, 'fox')",
    "SELECT highlight(zz) FROM docs WHERE match(t, 'fox')",
    "SELECT upper(highlight(t)) FROM docs WHERE match(t, 'fox')",
    "SELECT CASE WHEN match(t, 'fox') THEN 1 ELSE 0 END FROM docs",
    "SELECT id FROM docs WHERE match(t, 'fox', max_expansions=1.5)",
    "SELECT id FROM docs WHERE matchphrase(t, 'fox', operator='and')",
    "SELECT id FROM docs WHERE multimatch([t], 'fox', escape='true')",
    "SELECT id FROM docs WHERE wildcardquery(t, 'f', escape='true')",
    "SELECT id FROM docs WHERE query('fox', escape='tru')",
];

/// What PPL finds, the best first.
const PIPED: &[&str] = &[
    "source=docs | where match(t, 'quick fox') | fields id",
    "source=docs | where match(t, 'quick fox', operator='and') | fields id",
    "source=docs | where multi_match([t, u], 'red') | fields id",
    "source=docs | where multi_match(['t' ^ 2, 'u'], 'red') | fields id",
    "source=docs | where query_string([t], 'fox') | fields id",
    "source=docs | where simple_query_string([t], 'fox') | fields id",
    "source=docs | where match_bool_prefix(t, 'qui') | fields id",
    "source=docs | where match_phrase_prefix(t, 'quick br') | fields id",
    "source=docs | where query_string('fox') | fields id",
    "source=docs | where simple_query_string('fox') | fields id",
    "source=docs | where multi_match('fox') | fields id",
    "source=docs | where not match(t, 'quick') | fields id",
    "source=docs | where match(t, 'quick') or id = 4 | fields id",
    "source=docs | where match(t, 'fox') | fields id, _score",
    "source=docs | where match(t, 'fox') | sort _score | fields id, _score",
    "source=docs | where match(t, 'fox') | stats count()",
    "source=docs | where match(id, 3) | fields id",
    "source=docs | eval z = t | where match(z, 'fox') | fields id",
    "source=docs | where match(t, 'fox') and id > 1 | fields id, _score",
    "source=docs | where match(t, 'fox') | where id > 0 | fields id, _score",
    "source=docs | where match(t, 'fox') or match(u, 'red') | fields id, _score",
    "source=docs | where match(t, 'fox') or id = 2 | fields id, _score",
    "source=docs | where match(t, 'fox', boost=3) | fields id, _score",
    "source=docs | fields id, _score",
    "source=docs | where match(t, 'fox') | sort - _score | fields id",
    "source=docs | where match(t, 'fox') | sort id | fields id, _score",
    "source=docs | where id > 0 | fields id, _score",
    "source=docs | fields id, t | where match(t, 'fox') | fields id",
    "source=docs | rename t as z | where match(z, 'fox') | fields id",
    "source=docs | eval n = id + 1 | where match(t, 'fox') and n > 2 | fields id",
    "source=docs | sort id | where match(t, 'fox') | fields id",
    "source=docs | where _score > 0.35 | fields id",
    "source=docs | where match(t, 'fox') | head 1 | fields id",
    "source=docs | where match(t, 3) | fields id",
    "source=docs | where match('t', 'fox') | fields id",
    "source=docs | where match(t, 'fox', boost=2, lenient=true) | fields id",
    "source=docs | where multi_match([zz], 'fox') | fields id",
    "source=docs | where match(t, 'fox') = true | fields id",
    "source=docs | stats count(eval(match(t, 'fox'))) as c",
    "source=docs | where query_string([t^2, u], 'fox') | fields id",
    "source=docs | where not (match(t, 'quick') or id = 3) | fields id",
    "source=docs | eval s = _score * 2 | fields id, s | head 1",
    "source=docs | where match(t, 'fox') | eval s = _score + 1 | sort s | fields id, s",
    "source=docs | where like(k, 'a%') and match(t, 'fox') | fields id, _score",
    "source=docs | where k = 'a_b' and match(t, 'fox') | fields id, _score",
    "source=docs | where query_string('t:fox AND u:red') | fields id",
];

/// What PPL refuses.
const PIPED_REFUSED: &[&str] = &[
    "source=docs | eval x = match(t, 'quick') | fields id, x",
    "source=docs | where match(zz, 'quick') | fields id",
];

/// An index of four documents with words in two fields, in one shard so that they score alike everywhere.
async fn docs() -> String {
    let index = unique_name("sql-text");
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
        "id": {"type": "integer"}, "t": {"type": "text"}, "k": {"type": "keyword"}, "d": {"type": "date"},
        "u": {"type": "text", "fields": {"keyword": {"type": "keyword"}}},
    }}});
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let docs = [
        ("the quick brown fox", "red apple", "a_b"),
        ("quick lazy dog jumps", "green apple pie", "aXb"),
        ("brown bear sleeps", "blue sky", "abc"),
        ("fox and dog and fox", "red sky", "xyz"),
    ];
    for (id, (t, u, k)) in (1..).zip(docs) {
        let doc = json!({"id": id, "t": t, "u": u, "k": k, "d": format!("2024-01-0{id}")});
        let path = format!("/{index}/_doc/{id}");
        let (status, _) = call("PUT", &path, Some(&doc.to_string())).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    ok("POST", &format!("/{index}/_refresh"), None).await;
    index
}

/// `answer` in a line: its rows and the types of its columns, or its error.
pub fn line((status, body): &(StatusCode, Value)) -> String {
    let error = &body["error"];
    if !status.is_success() {
        return format!(
            "{} {} {} {}",
            status.as_u16(),
            error["type"],
            error["reason"],
            error["details"]
        );
    }
    let columns = body["schema"].as_array().into_iter().flatten();
    let types: Vec<&str> = columns
        .filter_map(|column| column["type"].as_str())
        .collect();
    format!("{} {}", types.join(","), body["datarows"])
}

#[rstest]
#[case::found("words_found_in_sql", false, FOUND)]
#[case::scores("scores_in_sql", false, SCORES)]
#[case::highlights("words_highlighted_in_sql", false, HIGHLIGHTS)]
#[case::refused("full_text_refused_in_sql", false, REFUSED)]
#[case::piped("words_found_in_ppl", true, PIPED)]
#[case::piped_refused("full_text_refused_in_ppl", true, PIPED_REFUSED)]
#[tokio::test]
async fn full_text(#[case] name: &str, #[case] is_ppl: bool, #[case] statements: &[&str]) {
    let index = docs().await;
    let mut answers = Vec::new();
    for statement in statements {
        let asked = statement.replacen("docs", &index, 1);
        let answer = if is_ppl {
            ppl(&asked).await
        } else {
            sql("", &asked).await
        };
        answers.push(format!("{statement}\n    {}", line(&answer)));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(name, answers.join("\n"));
}
