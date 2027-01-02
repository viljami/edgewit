use rstest::rstest;

use super::*;

fn tool(description: Option<&str>, attributes: &[(&str, &str)]) -> Tool {
    let attributes = attributes.iter();
    let attributes: Params = attributes
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    Tool {
        kind: "ListIndexTool".to_owned(),
        name: Some("list".to_owned()),
        description: description.map(str::to_owned),
        attributes: Some(attributes),
        ..Tool::default()
    }
}

#[test]
fn every_tool_is_found_by_its_name() {
    let names: Vec<&str> = all().iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "ListIndexTool",
            "IndexMappingTool",
            "SearchIndexTool",
            "VectorDBTool",
            "NeuralSparseSearchTool",
            "RAGTool",
            "MLModelTool",
            "ConnectorTool",
            "AgentTool",
            "WriteToScratchPadTool",
            "ReadFromScratchPadTool",
            "QueryPlanningTool",
        ]
    );
    for name in names {
        assert_eq!(find(name).unwrap().name, name);
    }
    assert!(find("PPLTool").is_none());
}

#[test]
fn a_tool_is_shown() {
    let shown = find("AgentTool").unwrap().show();
    let wanted = json!({
        "name": "AgentTool", "type": "AgentTool", "description": "Use this tool to run any agent.",
        "version": "undefined",
    });
    assert_eq!(shown, wanted);
    assert_eq!(find("AgentTool").unwrap().listed(), wanted);
    let tool = find("ListIndexTool").unwrap();
    assert_eq!(tool.listed()["attributes"]["strict"], false);
    assert_eq!(tool.show().get("attributes"), None);
}

#[rstest]
#[case::of_its_kind(None, None, "of the kind")]
#[case::its_own(Some("own"), None, "own")]
#[case::of_the_request(Some("own"), Some("asked"), "asked")]
fn a_model_is_told_what_a_tool_does(
    #[case] own: Option<&str>,
    #[case] asked: Option<&str>,
    #[case] told: &str,
) {
    let entry = Entry {
        description: "of the kind".to_owned(),
        ..find("AgentTool").unwrap().clone()
    };
    let asked = asked.map(|asked| ("list.description".to_owned(), asked.to_owned()));
    let offer = Offer::new(&tool(own, &[]), &entry, &asked.into_iter().collect());
    assert_eq!(
        (offer.name.as_str(), offer.description.as_str()),
        ("list", told)
    );
}

#[rstest]
#[case::any_input("AgentTool", &[], ANY_INPUT)]
#[case::its_own("AgentTool", &[("input_schema", "{}")], "{}")]
#[case::over_that_of_its_kind("ListIndexTool", &[("input_schema", "{}")], "{}")]
fn a_model_is_told_what_a_tool_takes(
    #[case] kind: &str,
    #[case] own: &[(&str, &str)],
    #[case] schema: &str,
) {
    let entry = find(kind).unwrap();
    let offer = Offer::new(&tool(None, own), entry, &Params::new());
    assert_eq!(offer.attributes["input_schema"], schema);
}

#[test]
fn a_schema_of_a_kind_is_text() {
    let entry = find("ListIndexTool").unwrap();
    let offer = Offer::new(&tool(None, &[]), entry, &Params::new());
    let schema: Value = serde_json::from_str(&offer.attributes["input_schema"]).unwrap();
    assert_eq!(schema["properties"]["indices"]["type"], "array");
}
