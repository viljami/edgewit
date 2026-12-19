//! Templates as OpenSearch renders them in pipelines.

use serde_json::{Map, Value, json};

use super::{Template, ValueSource};
use crate::ingest::document::Document;

fn document() -> Document {
    let source = json!({
        "s": "<a\"&b>", "n": 1, "f": 1.5, "b": true, "l": ["x", "y"], "m": {"k": "v"}, "nul": null
    });
    let source: Map<String, Value> = source.as_object().cloned().unwrap_or_default();
    Document::new(
        source,
        &[("_index", Some("logs".into()))],
        "2026-01-02T03:04:05Z".into(),
    )
}

#[test]
fn fields_are_written_escaped_unless_triple_braced() {
    let template =
        Template::parse("{{s}}|{{{s}}}|{{& s}}|{{n}}|{{f}}|{{b}}|{{l}}|{{m}}|{{m.k}}|{{l.0}}|{{missing}}|{{nul}}|{{! no}}")
            .unwrap();
    assert_eq!(
        template.render(&document()),
        "<a\\\"&b>|<a\"&b>|<a\"&b>|1|1.5|true|{0=x, 1=y}|{k=v}|v|x|||"
    );
}

#[test]
fn source_ingest_and_metadata_fields_are_in_the_model() {
    let template = Template::parse("{{_source.n}} {{_index}} {{_ingest.timestamp}}").unwrap();
    assert_eq!(template.render(&document()), "1 logs 2026-01-02T03:04:05Z");
}

#[test]
fn sections_are_refused_and_plain_text_is_known() {
    assert!(Template::parse("{{#l}}x{{/l}}").is_err());
    assert!(Template::parse("{{a").is_err());
    assert!(Template::parse("plain").unwrap().is_plain());
    assert!(!Template::parse("{{a}}").unwrap().is_plain());
}

#[test]
fn values_render_templates_inside_maps_and_lists() {
    let value = ValueSource::parse(&json!({"x": "{{n}}", "y": ["{{m.k}}", 3]})).unwrap();
    assert_eq!(value.render(&document()), json!({"x": "1", "y": ["v", 3]}));
}
