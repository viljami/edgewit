use super::*;

#[test]
fn a_step_shows_what_it_needs_and_brings() {
    let shown = show(Some("create_index,deploy_model")).unwrap();
    assert_eq!(
        shown,
        json!({
            "create_index": {"inputs": ["index_name", "configurations"], "outputs": ["index_name"], "required_plugins": []},
            "deploy_model": {"inputs": ["model_id"], "outputs": ["model_id"], "required_plugins": ["opensearch-ml"], "timeout": "15s"},
        })
    );
    assert_eq!(show(None).unwrap().as_object().unwrap().len(), STEPS.len());
    let refusal = show(Some("create_index,nix")).unwrap_err();
    assert_eq!(
        refusal,
        Refusal::bad("Failed to retrieve workflow step json.")
    );
}

#[test]
fn an_unknown_step_is_not_implemented() {
    assert_eq!(find("noop").unwrap().name, "noop");
    let refusal = find("nix").unwrap_err();
    let reason = "Workflow step type [nix] is not implemented.";
    assert_eq!(refusal, Refusal::new(501, reason));
}

#[test]
fn a_step_takes_ten_seconds_unless_it_says_otherwise() {
    assert_eq!(find("noop").unwrap().seconds(), 10);
    assert_eq!(find("deploy_model").unwrap().seconds(), 15);
}

#[test]
fn every_update_is_a_step() {
    for step in &STEPS {
        if let Some(update) = step.update {
            assert!(find(update).is_ok(), "{update}");
        }
    }
}

/// Each step with how many inputs it needs and takes besides, its outputs, its seconds, what it makes and what changes that.
/// The plugin of OpenSearch says the same with its `_steps`.
#[test]
fn the_steps_are_those_of_opensearch() {
    let lines = STEPS.iter().map(|step| {
        let ml = if step.is_ml { "ml" } else { "" };
        format!(
            "{} {}+{} [{}] {ml} {}s {} {}",
            step.name,
            step.inputs.len(),
            step.also.len(),
            step.outputs.join(","),
            step.seconds(),
            step.makes.unwrap_or("-"),
            step.update.unwrap_or("-"),
        )
    });
    let lines: Vec<String> = lines.collect();
    let wanted = [
        "noop 0+1 []  10s - -",
        "create_index 2+0 [index_name]  10s index_name update_index",
        "update_index 2+0 [index_name]  10s - -",
        "reindex 2+5 [reindex]  10s - -",
        "create_connector 7+6 [connector_id] ml 60s connector_id -",
        "register_local_custom_model 9+8 [model_id,register_model_status] ml 60s model_id -",
        "register_local_sparse_encoding_model 3+8 [model_id,register_model_status,function_name,model_content_hash_value,url] ml 60s model_id -",
        "register_local_pretrained_model 3+5 [model_id,register_model_status] ml 60s model_id -",
        "register_remote_model 2+10 [model_id,register_model_status] ml 10s model_id -",
        "register_model_group 1+4 [model_group_id,model_group_status] ml 10s model_group_id -",
        "deploy_model 1+0 [model_id] ml 15s model_id -",
        "undeploy_model 1+0 [success] ml 10s - -",
        "delete_model 1+0 [model_id] ml 10s - -",
        "delete_connector 1+0 [connector_id] ml 10s - -",
        "register_agent 2+10 [agent_id] ml 10s agent_id -",
        "delete_agent 1+0 [agent_id] ml 10s - -",
        "create_tool 1+6 [tools] ml 10s - -",
        "create_ingest_pipeline 2+0 [pipeline_id]  10s pipeline_id update_ingest_pipeline",
        "update_ingest_pipeline 2+0 [pipeline_id]  10s - -",
        "create_search_pipeline 2+0 [pipeline_id]  10s pipeline_id update_search_pipeline",
        "update_search_pipeline 2+0 [pipeline_id]  10s - -",
    ];
    assert_eq!(lines, wanted);
}
