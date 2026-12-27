use std::collections::HashSet;

use super::*;

fn at(now: i64) -> At<'static> {
    At {
        now,
        node: "n",
        new_id: &|| Ok("new".to_owned()),
    }
}

fn body(id: &str) -> Value {
    json!({"name": "a", "type": "flow", "agent_id": id})
}

#[test]
fn an_agent_is_kept_changed_and_removed() {
    let mut registry = Registry::default();
    let made = registry.create_agent(&body("a"), at(1)).unwrap();
    assert_eq!(made, json!({"agent_id": "a"}));
    let unnamed = json!({"name": "b", "type": "flow"});
    let made = registry.create_agent(&unnamed, at(1)).unwrap();
    assert_eq!(made, json!({"agent_id": "new"}));
    let changed = registry
        .update_agent("a", &json!({"name": "c"}), at(2))
        .unwrap();
    assert_eq!(
        (&changed["result"], &changed["_index"]),
        (&json!("updated"), &json!(AGENTS))
    );
    let kept = registry.agent("a").unwrap();
    assert_eq!(
        (
            kept.name.as_str(),
            kept.created_time,
            kept.last_updated_time
        ),
        ("c", 1, 2)
    );
    assert_eq!(registry.delete_agent("a").unwrap()["result"], "deleted");
    assert!(registry.agent("a").is_err());
}

#[test]
fn an_agent_that_plans_has_one_that_does_the_steps() {
    let mut registry = Registry::default();
    let mut agent = json!({
        "name": "p", "type": "plan_execute_and_reflect", "agent_id": "p", "app_type": "a",
        "llm": {"model_id": "m"}, "tools": [{"type": "ListIndexTool"}],
    });
    registry.create_agent(&agent, at(1)).unwrap();
    let named = |id: &str| {
        Some(std::collections::BTreeMap::from([(
            EXECUTOR.to_owned(),
            id.to_owned(),
        )]))
    };
    let kept = registry.agent("p").unwrap();
    assert_eq!(kept.parameters, named("new"));
    let does = registry.agent("new").unwrap();
    assert_eq!(
        (does.name.as_str(), does.kind.as_str()),
        ("p (ReAct)", "CONVERSATIONAL")
    );
    let description = "Execution Agent for Plan Execute Reflect - p";
    assert_eq!(does.description.as_deref(), Some(description));
    assert_eq!(
        (&does.llm, &does.tools, &does.parameters),
        (&kept.llm, &kept.tools, &None)
    );
    // Another agent does them when the request names one.
    let mut registry = Registry::default();
    agent["parameters"] = json!({EXECUTOR: "e"});
    registry.create_agent(&agent, at(1)).unwrap();
    assert_eq!(registry.agent("p").unwrap().parameters, named("e"));
    assert!(registry.agent("new").is_err());
}

#[test]
fn an_agent_that_is_not_there() {
    let mut registry = Registry::default();
    let reason = |refusal: Refusal| (refusal.status, refusal.reason);
    let said = [
        registry.agent("x").map(drop),
        registry.update_agent("x", &json!({}), at(1)).map(drop),
        registry.delete_agent("x").map(drop),
    ]
    .map(|answer| reason(answer.unwrap_err()));
    let wanted = [
        "Failed to find agent with the provided agent id: x",
        "Failed to get agent with ID x",
        "Fail to find ml agent",
    ]
    .map(|why| (404, why.to_owned()));
    assert_eq!(said, wanted);
}

#[test]
fn a_task_has_the_answer_of_an_agent() {
    let mut registry = Registry::default();
    let place = Map::from_iter([("memory_id".to_owned(), json!("m"))]);
    let task = registry.begin_agent(place, at(1)).unwrap();
    let shown = registry.task(&task).unwrap().show();
    assert_eq!(
        (&shown["state"], &shown["task_type"]),
        (&json!("CREATED"), &json!("AGENT_EXECUTION"))
    );
    let answer = Map::from_iter([("inference_results".to_owned(), json!([]))]);
    registry.end_agent(&task, Ok(answer), at(2));
    let shown = registry.task(&task).unwrap().show();
    assert_eq!(shown["state"], "COMPLETED");
    assert_eq!(
        shown["response"],
        json!({"memory_id": "m", "inference_results": []})
    );
}

#[test]
fn a_task_says_why_an_agent_failed() {
    let mut registry = Registry::default();
    for (answer, why) in [
        (Err("no".to_owned()), "no"),
        (
            Ok(Map::from_iter([(
                "a".to_owned(),
                "x".repeat(MAX_ANSWER).into(),
            )])),
            "the answer has more than 262144 bytes, which is more than a task keeps",
        ),
    ] {
        let task = registry.begin_agent(Map::new(), at(1)).unwrap();
        registry.end_agent(&task, answer, at(2));
        let shown = registry.task(&task).unwrap().show();
        assert_eq!(
            (&shown["state"], &shown["response"]),
            (&json!("FAILED"), &json!({"error_message": why}))
        );
    }
}

#[test]
fn a_task_that_nobody_works_on_failed() {
    let mut registry = Registry::default();
    let task = registry.begin_agent(Map::new(), at(1)).unwrap();
    registry.end_lost("n", &HashSet::from([task.clone()]), 2);
    assert_eq!(registry.task(&task).unwrap().show()["state"], "CREATED");
    registry.end_lost("n", &HashSet::new(), 2);
    assert_eq!(registry.task(&task).unwrap().show()["state"], "FAILED");
}

#[test]
fn an_answer_for_a_task_that_is_gone_is_dropped() {
    let mut registry = Registry::default();
    registry.end_agent("x", Ok(Map::new()), at(1));
    assert!(registry.task("x").is_err());
}
