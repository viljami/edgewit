use rstest::rstest;

use super::*;
use crate::check;

fn all() -> Brought {
    serde_json::from_str(CASES).unwrap()
}

/// The template of the use case `name`, with `x` for all that is required.
fn made(name: &str, body: &Value) -> Value {
    let case = &all().cases[name];
    let mut given = json!({});
    for name in &case.required {
        given[name] = "x".into();
    }
    for (name, value) in body.as_object().unwrap() {
        given[name] = value.clone();
    }
    json!(template(name, Some(&given)).unwrap())
}

fn node<'a>(template: &'a Value, id: &str) -> &'a Value {
    let nodes = template["workflows"]["provision"]["nodes"].as_array();
    let mut nodes = nodes.unwrap().iter();
    nodes.find(|node| node["id"] == id).unwrap()
}

fn configurations(template: &Value, id: &str) -> Value {
    let text = &node(template, id)["user_inputs"]["configurations"];
    serde_json::from_str(text.as_str().unwrap()).unwrap()
}

#[test]
fn every_use_case_can_be_carried_out() {
    let all = all();
    for (name, case) in &all.cases {
        let template: Template = serde_json::from_value(made(name, &json!({}))).unwrap();
        check::check(&template, "w", 50).unwrap();
        for part in &case.steps {
            assert!(all.steps.contains_key(part), "{name}: {part}");
        }
        for part in &case.defaults {
            assert!(all.defaults.contains_key(part), "{name}: {part}");
        }
        // Only what another step brings is left to be filled in.
        let nodes = &template.workflows[PROVISION].nodes;
        let mut text = json!(nodes).to_string();
        for node in nodes {
            for name in ["model_id", "agent_id"] {
                text = text.replace(&format!("${{{{{}.{name}}}}}", node.id), "");
            }
        }
        assert!(!text.contains("${{"), "{name}: {text}");
    }
}

#[test]
fn an_agent_that_writes_queries_is_set_up_with_its_tools() {
    let flow = made("agentic_search_with_flow_agent", &json!({}));
    let version = json!({"template": "1.0.0", "compatibility": ["3.2.0", "3.6.0"]});
    assert_eq!(flow["version"], version);
    assert_eq!(flow["use_case"], "AGENTIC_SEARCH_WITH_FLOW_AGENT");
    let agent = &node(&flow, "register_agent")["user_inputs"];
    assert_eq!(
        (&agent["type"], &agent["llm"]),
        (&json!("flow"), &Value::Null)
    );
    let shown = json!([{"agentic_context": {"dsl_query": true}}]);
    let pipeline = configurations(&flow, "create_search_pipeline");
    assert_eq!(pipeline["response_processors"], shown);

    let rounds = json!({"register_agent.max_iteration": "3"});
    let talk = made("agentic_search_with_conversational_agent", &rounds);
    let agent = node(&talk, "register_agent");
    let llm = agent["user_inputs"]["llm"].to_string();
    assert!(llm.contains("max_iteration") && llm.contains('3'), "{llm}");
    for tool in [
        "query_planning_tool",
        "list_index_tool",
        "index_mapping_tool",
    ] {
        assert_eq!(agent["previous_node_inputs"][tool], "tools");
    }
}

#[test]
fn a_use_case_sets_up_what_opensearch_sets_up() {
    let made = made(
        "hybrid_search",
        &json!({"create_index.name": "mine", "other": 1}),
    );
    assert_eq!(made["use_case"], "HYBRID_SEARCH");
    assert_eq!(
        made["version"],
        json!({"template": "1.0.0", "compatibility": ["2.12.0", "3.0.0"]})
    );
    let ingest = configurations(&made, "create_ingest_pipeline");
    assert_eq!(
        ingest["processors"],
        json!([{"text_embedding": {"model_id": "x", "field_map": {"passage_text": "passage_embedding"}}}])
    );
    assert_eq!(
        node(&made, "create_index")["user_inputs"]["index_name"],
        "mine"
    );
    let index = configurations(&made, "create_index");
    assert_eq!(
        index["settings"]["index.search.default_pipeline"],
        "nlp-search-pipeline"
    );
    assert_eq!(
        index["mappings"]["properties"]["passage_embedding"]["dimension"],
        "1024"
    );
    assert!(!made.to_string().contains("other"));
}

#[test]
fn what_stands_for_nothing_is_left_out() {
    let made = made("semantic_search_with_cohere_embedding", &json!({}));
    let index = configurations(&made, "create_index");
    assert_eq!(index["settings"].get("index.search.default_pipeline"), None);
    let connector = &node(&made, "create_connector")["user_inputs"];
    assert_eq!(connector["credential"], json!({"key": "x"}));
    assert_eq!(
        connector["parameters"],
        json!({"input_type": "search_document", "model": "embed-english-v3.0", "truncate": "END"})
    );
    let ingest = node(&made, "create_ingest_pipeline");
    assert_eq!(
        ingest["previous_node_inputs"],
        json!({"register_model": "model_id"})
    );
    let ingest = configurations(&made, "create_ingest_pipeline");
    let embedding = &ingest["processors"][0]["text_embedding"];
    assert_eq!(embedding["model_id"], "${{register_model.model_id}}");
}

#[test]
fn what_is_given_is_not_filled_in() {
    let name = "${{create_index.name}}";
    let made = made("semantic_search", &json!({"create_index.name": name}));
    assert_eq!(
        node(&made, "create_index")["user_inputs"]["index_name"],
        name
    );
}

#[rstest]
#[case::as_it_is(json!({}), json!(["text"]))]
#[case::another_one(
    json!({"create_search_pipeline.retrieval_augmented_generation.context_field_list": ["a", "b"]}),
    json!(["a", "b"])
)]
fn a_parameter_can_be_a_list(#[case] body: Value, #[case] fields: Value) {
    let made = made("conversational_search_with_llm_deploy", &body);
    let pipeline = configurations(&made, "create_search_pipeline");
    let answers = &pipeline["response_processors"][0]["retrieval_augmented_generation"];
    assert_eq!(answers["context_field_list"], fields);
}

#[rstest]
#[case::unknown(
    "nix",
    None,
    "Unable to find substitution ready file for use case: nix"
)]
#[case::without_a_body(
    "semantic_search",
    None,
    "Missing the following required parameters for use case [semantic_search] : [create_ingest_pipeline.model_id]"
)]
#[case::without_one(
    "semantic_search_with_reindex",
    Some(json!({"create_connector.credential.key": "test-token"})),
    "Missing the following required parameters for use case [semantic_search_with_reindex] : [reindex.source_index]"
)]
#[case::no_map("semantic_search", Some(json!([1])), "failure parsing request body when a use case is given")]
fn a_use_case_is_refused(#[case] name: &str, #[case] body: Option<Value>, #[case] reason: &str) {
    let refusal = template(name, body.as_ref()).unwrap_err();
    assert_eq!(refusal.status, 400);
    assert!(refusal.reason.starts_with(reason), "{}", refusal.reason);
}

#[test]
fn a_search_for_images_gets_a_vector_of_each_text_and_image() {
    let own = made(
        "multimodal_search",
        &json!({"text_image_embedding.embedding": "v", "create_ingest_pipeline.model_id": "m"}),
    );
    assert_eq!(own["use_case"], "MULTIMODAL_SEARCH");
    let fields = json!({"text": "image_description", "image": "image_binary"});
    let embed = |model: &str, vector: &str| json!([{"text_image_embedding": {"model_id": model, "embedding": vector, "field_map": fields}}]);
    let processors =
        |made: &Value| configurations(made, "create_ingest_pipeline")["processors"].clone();
    assert_eq!(processors(&own), embed("m", "v"));
    let index = configurations(&own, "create_index");
    let method = json!({"engine": "lucene", "name": "hnsw", "parameters": {}});
    assert_eq!(
        index["mappings"]["properties"],
        json!({
            "v": {"type": "knn_vector", "dimension": "1024", "method": method},
            "image_description": {"type": "text"},
            "image_binary": {"type": "text"},
        })
    );
    let titan = made("multimodal_search_with_bedrock_titan", &json!({}));
    assert_eq!(
        processors(&titan),
        embed("${{register_model.model_id}}", "vector_embedding")
    );
    let connector = &node(&titan, "create_connector")["user_inputs"]["parameters"];
    assert!(
        connector
            .to_string()
            .contains("input_docs_processed_step_size"),
        "{connector}"
    );
}
