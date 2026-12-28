use rstest::rstest;
use serde_json::{Value, json};

use super::{Asked, Cost, Ended, Record, Usage, Who};
use crate::insights::tests::record;

fn usage(number: u64) -> Usage {
    Usage {
        node: format!("n{number}"),
        number,
        nanos: number,
        bytes: number * 10,
    }
}

#[test]
fn a_record_shows_the_whole_cost_and_that_of_each_part() {
    let record = record(7, vec![usage(1), usage(2)]);
    let measured = |number: u64| json!({"number": number, "count": 1, "aggregationType": "NONE"});
    let part = |number: u64| {
        json!({
            "action": "indices:data/read/search[phase/query]",
            "taskId": number,
            "parentTaskId": 7,
            "nodeId": format!("n{number}"),
            "taskResourceUsage": {"cpu_time_in_nanos": number, "memory_in_bytes": number * 10},
        })
    };
    let mut expected = json!({
        "timestamp": record.at,
        "id": record.id,
        "search_type": "query_then_fetch",
        "failed": false,
        "group_by": "NONE",
        "indices": ["a", "b*"],
        "wlm_group_id": "g",
        "labels": {},
        "total_shards": 3,
        "node_id": "n",
        "source_truncated": false,
        "measurements": {"latency": measured(7), "cpu": measured(3), "memory": measured(30)},
    });
    assert_eq!(record.shown(false), expected);
    expected["source"] = json!(r#"{"size":1}"#);
    expected["phase_latency_map"] = json!({"query": 7, "fetch": 0, "expand": 0});
    expected["task_resource_usages"] = json!([part(1), part(2)]);
    assert_eq!(record.shown(true), expected);
    expected["id"] = json!("n:7");
    expected["top_n_id"] = json!(record.id);
    expected["status"] = json!("completed");
    expected["source"] = json!({"size": 1});
    assert_eq!(record.finished(), expected);
}

#[test]
fn a_cut_source_stays_text_and_a_part_without_a_task_has_no_parent() {
    let asked = Asked::count("a", &r#"{"size":1}"#.into());
    let cost = Cost::new(1, vec![usage(1)]);
    let record = Record::new((&asked, None), Who::default(), (cost, Ended::Cancelled), 4);
    let shown = record.finished();
    assert_eq!(shown["source"], r#"{"si"#);
    assert_eq!(shown["status"], "cancelled");
    assert_eq!(shown["task_resource_usages"][0]["parentTaskId"], -1);
}

#[test]
fn a_failed_search_of_all_indices_has_no_shards() {
    let mut asked = Asked::count("", &"".into());
    asked.dfs = true;
    let cost = Cost::new(1, Vec::new());
    let shown = Record::new((&asked, None), Who::default(), (cost, Ended::Failed), 100).shown(true);
    let expected = [
        ("failed", json!(true)),
        ("indices", json!([])),
        ("total_shards", json!(0)),
        ("search_type", json!("dfs_query_then_fetch")),
        ("source", json!("{}")),
    ];
    for (key, value) in expected {
        assert_eq!(shown[key], value, "{key}");
    }
}

#[rstest]
#[case::whole(9, r#"{"q":"ä"}"#, false)]
#[case::cut_after_a_wide_letter(7, r#"{"q":"ä"#, true)]
#[case::cut_before_it(6, r#"{"q":""#, true)]
#[case::nothing(0, "", true)]
fn a_source_has_so_many_letters(
    #[case] longest: usize,
    #[case] source: &str,
    #[case] is_truncated: bool,
) {
    let asked = Asked::count("a", &r#"{"q":"ä"}"#.into());
    let cost = Cost::new(1, Vec::new());
    let shown = Record::new(
        (&asked, None),
        Who::default(),
        (cost, Ended::Failed),
        longest,
    )
    .shown(true);
    assert_eq!(shown["source"], source);
    assert_eq!(shown["source_truncated"], is_truncated);
}

#[test]
fn a_record_names_who_asked() {
    let asked = Asked::count("a", &"{}".into());
    let user = |roles: &[&str]| {
        let backend = roles.iter().map(|role| format!("b{role}")).collect();
        let roles = roles.iter().map(|role| (*role).to_owned()).collect();
        Some(("u".to_owned(), roles, backend))
    };
    let shown = |who: Who| {
        Record::new(
            (&asked, None),
            who,
            (Cost::new(1, vec![]), Ended::Failed),
            9,
        )
        .shown(false)
    };
    let known = shown(Who {
        user: user(&["r"]),
        label: Some("l".to_owned()),
        ..Who::default()
    });
    assert_eq!(known["labels"], json!({"X-Opaque-Id": "l"}));
    assert_eq!(known["username"], "u");
    assert_eq!(known["user_roles"], json!(["r"]));
    assert_eq!(known["backend_roles"], json!(["br"]));
    let without_roles = shown(Who {
        user: user(&[]),
        ..Who::default()
    });
    assert_eq!(without_roles["username"], "u");
    for key in ["user_roles", "backend_roles"] {
        assert_eq!(without_roles.get(key), None::<&Value>, "{key}");
    }
}
