//! The mapping model: what `parse` accepts and refuses with OpenSearch's messages, and how `render` shows it.

use rstest::rstest;
use serde_json::{Value, json};

use super::{Dynamic, FieldType, MappingUpdate, Mappings, Properties};
use crate::{analysis::registry::Analyzers, error::ErrorKind};

fn parsed(value: &Value) -> Mappings {
    Mappings::parse(value).expect("accepted mappings")
}

fn fields(pairs: &[(&str, FieldType)]) -> Properties {
    pairs
        .iter()
        .map(|(name, field)| ((*name).to_owned(), field.clone()))
        .collect()
}

#[test]
fn empty_is_dynamic_true_without_fields() {
    assert_eq!(parsed(&json!({})), Mappings::default());
    assert_eq!(Mappings::default().dynamic, Dynamic::True);
}

#[rstest]
#[case::keyword("keyword", FieldType::Keyword)]
#[case::long("long", FieldType::Long)]
#[case::integer("integer", FieldType::Integer)]
#[case::short("short", FieldType::Short)]
#[case::byte("byte", FieldType::Byte)]
#[case::double("double", FieldType::Double)]
#[case::float("float", FieldType::Float)]
#[case::unsigned_long("unsigned_long", FieldType::UnsignedLong)]
#[case::half_float("half_float", FieldType::HalfFloat)]
#[case::boolean("boolean", FieldType::Boolean)]
#[case::date("date", FieldType::Date(None))]
#[case::object("object", FieldType::Object(Properties::new()))]
fn each_type_round_trips_its_name(#[case] name: &str, #[case] expected: FieldType) {
    let mappings = parsed(&json!({"properties": {"f": {"type": name}}}));
    assert_eq!(mappings.properties, fields(&[("f", expected.clone())]));
    assert_eq!(expected.name(), name);
}

#[rstest]
#[case::explicit_object(json!({"type": "object", "properties": {"x": {"type": "long"}}}))]
#[case::implicit_object(json!({"properties": {"x": {"type": "long"}}}))]
fn object_holds_its_fields(#[case] field: Value) {
    let mappings = parsed(&json!({"dynamic": "strict", "properties": {"o": field}}));
    let inner = fields(&[("x", FieldType::Long)]);
    assert_eq!(
        mappings.properties,
        fields(&[("o", FieldType::Object(inner))])
    );
}

#[rstest]
#[case::dotted(json!({"a.b": {"type": "keyword"}, "a.c": {"type": "long"}}))]
#[case::dotted_and_nested(json!({"a.b": {"type": "keyword"}, "a": {"properties": {"c": {"type": "long"}}}}))]
#[case::nested(json!({"a": {"type": "object", "properties": {"b": {"type": "keyword"}, "c": {"type": "long"}}}}))]
fn dotted_names_expand_into_objects(#[case] properties: Value) {
    let mappings = parsed(&json!({"properties": properties}));
    let inner = fields(&[("b", FieldType::Keyword), ("c", FieldType::Long)]);
    assert_eq!(
        mappings.properties,
        fields(&[("a", FieldType::Object(inner))])
    );
}

#[test]
fn deep_dotted_name_expands_every_level() {
    let mappings = parsed(&json!({"properties": {"a.b.c": {"type": "boolean"}}}));
    let c = fields(&[("c", FieldType::Boolean)]);
    let b = fields(&[("b", FieldType::Object(c))]);
    assert_eq!(mappings.properties, fields(&[("a", FieldType::Object(b))]));
}

#[rstest]
#[case::unknown_root_key(
    json!({"bogus": 1}),
    "Root mapping definition has unsupported parameters:  [bogus : 1]"
)]
#[case::root_not_object(json!([]), "Root mapping definition must be an object")]
#[case::unknown_parameter(
    json!({"properties": {"f": {"type": "keyword", "bogus": 1}}}),
    "unknown parameter [bogus] on mapper [f] of type [keyword]"
)]
#[case::properties_on_leaf(
    json!({"properties": {"f": {"type": "long", "properties": {}}}}),
    "unknown parameter [properties] on mapper [f] of type [long]"
)]
#[case::pattern_letter_edgewit_lacks(
    json!({"properties": {"d": {"type": "date", "format": "epoch_millis||yyyy B"}}}),
    "date format [epoch_millis||yyyy B] on field [d] is not supported by Edgewit"
)]
#[case::format_on_keyword(
    json!({"properties": {"k": {"type": "keyword", "format": "epoch_millis"}}}),
    "unknown parameter [format] on mapper [k] of type [keyword]"
)]
#[case::unknown_type(
    json!({"properties": {"f": {"type": "nope"}}}),
    "No handler for type [nope] declared on field [f]"
)]
#[case::object_multi_field(
    json!({"properties": {"msg": {"type": "text", "fields": {"o": {"properties": {}}}}}}),
    "no type specified for property [o]"
)]
#[case::text_parameter_on_keyword(
    json!({"properties": {"k": {"type": "keyword", "analyzer": "simple"}}}),
    "unknown parameter [analyzer] on mapper [k] of type [keyword]"
)]
#[case::percolator(
    json!({"properties": {"q": {"type": "percolator", "index": false}}}),
    "Mapping definition for [q] has unsupported parameters:  [index : false]"
)]
#[case::sparse_vector(
    json!({"properties": {"addr": {"type": "sparse_vector"}}}),
    "type [sparse_vector] on field [addr] is not supported by Edgewit"
)]
#[case::no_type(json!({"properties": {"f": {}}}), "No type specified for field [f]")]
#[case::nested_field_error(
    json!({"properties": {"o": {"properties": {"x": {"type": "nope"}}}}}),
    "No handler for type [nope] declared on field [x]"
)]
#[case::field_not_object(
    json!({"properties": {"f": "keyword"}}),
    "Expected map for property [fields] on field [f]"
)]
#[case::dotted_conflicts_with_leaf(
    json!({"properties": {"a": {"type": "keyword"}, "a.b": {"type": "long"}}}),
    "mapper [a] cannot be changed from type [keyword] to [object]"
)]
#[case::dotted_leaf_type_conflict(
    json!({"properties": {"a.b": {"type": "keyword"}, "a": {"properties": {"b": {"type": "long"}}}}}),
    "mapper [b] cannot be changed from type [long] to [keyword]"
)]
fn refused(#[case] value: Value, #[case] reason_prefix: &str) {
    let err = Mappings::parse(&value).expect_err("refused mappings");
    assert_eq!(err.kind, ErrorKind::MapperParsingException, "{value}");
    assert!(
        err.reason.starts_with(reason_prefix),
        "{value}: {}",
        err.reason
    );
}

/// OpenSearch calls every value a string here. With its neural search plugin it has other words for it, so the compat
/// tests leave it out.
#[rstest]
#[case::number(json!(3))]
#[case::null(json!(null))]
fn a_field_must_be_an_object(#[case] field: Value) {
    let refused = Mappings::parse(&json!({"properties": {"a": field}})).unwrap_err();
    let reason = "Expected map for property [fields] on field [a] but got a class java.lang.String";
    assert_eq!(refused.reason, reason);
}

/// An empty PHP array becomes an empty list. With its neural search plugin OpenSearch answers other than a list or an
/// object inside a field with a 500.
#[test]
fn properties_may_be_an_empty_list() {
    let mappings = Mappings::parse(&json!({"properties": []})).unwrap();
    assert!(mappings.properties.is_empty());
    for bad in [json!([1]), json!(3)] {
        let inside = json!({"properties": {"a": {"properties": bad}}});
        for mappings in [json!({"properties": bad}), inside] {
            let refused = Mappings::parse(&mappings).unwrap_err();
            assert_eq!(refused.reason, "properties must be a map type");
        }
    }
}

#[rstest]
#[case::boolean(json!(false))]
#[case::string(json!("false"))]
fn dynamic_false_is_stored_and_shown_as_a_string(#[case] dynamic: Value) {
    let mappings = parsed(&json!({"dynamic": dynamic}));
    assert_eq!(mappings.dynamic, Dynamic::False);
    assert_eq!(mappings.render(), json!({"dynamic": "false"}));
}

#[rstest]
#[case::boolean(json!(true))]
#[case::string(json!("true"))]
fn dynamic_true_is_stored_and_shown_as_a_string(#[case] dynamic: Value) {
    let mappings = parsed(&json!({"dynamic": dynamic}));
    assert_eq!(mappings.dynamic, Dynamic::True);
    assert_eq!(mappings.render(), json!({"dynamic": "true"}));
}

#[test]
fn render_shows_opensearch_get_shape() {
    let value = json!({
        "dynamic": "strict",
        "properties": {
            "lvl": {"type": "keyword"},
            "o": {"type": "object", "properties": {"x": {"type": "keyword"}}},
            "empty": {"type": "object"}
        }
    });
    let expected = json!({
        "dynamic": "strict",
        "properties": {
            "empty": {"type": "object"},
            "lvl": {"type": "keyword"},
            "o": {"properties": {"x": {"type": "keyword"}}}
        }
    });
    assert_eq!(parsed(&value).render(), expected);
}

#[rstest]
#[case::default_spelled_out("strict_date_optional_time||epoch_millis", None)]
#[case::single("epoch_second", Some("epoch_second"))]
#[case::joined(
    "strict_date_time||date_optional_time||epoch_second",
    Some("strict_date_time||date_optional_time||epoch_second")
)]
fn date_format_is_kept_unless_default(#[case] format: &str, #[case] stored: Option<&str>) {
    let mappings = parsed(&json!({"properties": {"t": {"type": "date", "format": format}}}));
    let expected = FieldType::Date(stored.map(str::to_owned));
    assert_eq!(mappings.properties, fields(&[("t", expected)]));
    let shown = stored.map_or_else(
        || json!({"type": "date"}),
        |format| json!({"type": "date", "format": format}),
    );
    assert_eq!(mappings.render()["properties"]["t"], shown);
}

/// OpenSearch shows `dynamic` only when the index was given it.
#[test]
fn render_without_fields_or_a_given_dynamic_is_empty() {
    assert_eq!(parsed(&json!({})).render(), json!({}));
    assert_eq!(Mappings::default().render(), json!({}));
}

#[test]
fn a_catalog_from_before_3_shows_its_dynamic() {
    let stored: Mappings = serde_json::from_str(r#"{"dynamic":"strict"}"#).unwrap();
    assert_eq!(stored.render(), json!({"dynamic": "strict"}));
}

#[test]
fn serde_round_trips_for_the_catalog() {
    let mappings = parsed(&json!({"properties": {"o": {"properties": {"x": {"type": "date"}}}}}));
    let stored = serde_json::to_string(&mappings).unwrap();
    assert_eq!(serde_json::from_str::<Mappings>(&stored).unwrap(), mappings);
}

/// OpenSearch refuses an unknown analyzer as an illegal argument, which create-index wraps.
#[rstest]
#[case::unknown(
    "nope",
    ErrorKind::IllegalArgumentException,
    "analyzer [nope] has not been configured in mappings"
)]
fn analyzers_that_the_index_does_not_have(
    #[case] name: &str,
    #[case] kind: ErrorKind,
    #[case] reason: &str,
) {
    let value = json!({"properties": {"msg": {"type": "text", "analyzer": name}}});
    let mut mappings = Mappings::parse(&value).unwrap();

    let err = mappings.bind(&Analyzers::builtin()).unwrap_err();

    assert_eq!((err.kind, err.reason.as_str()), (kind, reason));
}

/// The parameters OpenSearch Dashboards' saved-objects index uses, shown back as given.
#[test]
fn parameters_that_change_no_type_are_kept() {
    let value = json!({
        "dynamic": "strict",
        "_meta": {"migrationMappingPropertyHashes": {"config": "c63748b7"}},
        "properties": {
            "config": {"dynamic": false, "properties": {"buildNum": {"type": "keyword"}}},
            "migrationVersion": {"dynamic": "true", "type": "object"},
            "query": {"properties": {"filters": {"type": "object", "enabled": false}}},
            "references": {"type": "nested", "properties": {"id": {"type": "keyword"}}},
            "hits": {"type": "integer", "index": false, "doc_values": false},
            "title": {"type": "text", "index": false},
            "name": {"type": "keyword", "ignore_above": 256},
        },
    });
    let mappings = parsed(&value);
    assert_eq!(mappings.dynamic_at("config"), Dynamic::False);
    assert_eq!(mappings.dynamic_at("config.buildNum"), Dynamic::False);
    assert_eq!(mappings.dynamic_at("migrationVersion"), Dynamic::True);
    assert_eq!(mappings.dynamic_at("references"), Dynamic::Strict);
    assert!(!mappings.enabled("query.filters"));
    assert!(mappings.enabled("query"));
    assert!(mappings.may_add_fields());
    assert_eq!(
        mappings.render(),
        json!({
            "dynamic": "strict",
            "_meta": {"migrationMappingPropertyHashes": {"config": "c63748b7"}},
            "properties": {
                "config": {"dynamic": "false", "properties": {"buildNum": {"type": "keyword"}}},
                "hits": {"type": "integer", "index": false, "doc_values": false},
                "migrationVersion": {"type": "object", "dynamic": "true"},
                "name": {"type": "keyword", "ignore_above": 256},
                "query": {"properties": {"filters": {"type": "object", "enabled": false}}},
                "references": {"type": "nested", "properties": {"id": {"type": "keyword"}}},
                "title": {"type": "text", "index": false},
            },
        })
    );
    let stored = serde_json::to_string(&mappings).unwrap();
    assert_eq!(serde_json::from_str::<Mappings>(&stored).unwrap(), mappings);
}

#[rstest]
#[case::pattern("yyyy-MM-dd")]
#[case::patterns_and_names("yyyy/MM/dd HH:mm:ss Z||dd.MM.yyyy||epoch_millis")]
#[case::optional_section("yyyy-MM-dd[ HH:mm[:ss]]")]
#[case::legacy_prefix("8yyyy-MM")]
fn java_date_patterns_are_kept(#[case] format: &str) {
    let mappings = parsed(&json!({"properties": {"d": {"type": "date", "format": format}}}));
    assert_eq!(
        mappings.properties,
        fields(&[("d", FieldType::Date(Some(format.to_owned())))])
    );
}

#[rstest]
#[case::unknown_letter(
    "yyyy-bb",
    "Error parsing [format] on field [d]: Invalid format: [yyyy-bb]: Unknown pattern letter: b"
)]
#[case::too_many_letters(
    "dd.MM.yyyy||HHH",
    "Error parsing [format] on field [d]: Invalid format: [HHH]: Too many pattern letters: H"
)]
#[case::empty_part(
    "yyyy||",
    "Error parsing [format] on field [d]: Cannot have empty element in multi date format pattern: yyyy||"
)]
#[case::empty("", "Error parsing [format] on field [d]: No date pattern provided")]
#[case::open_literal(
    "yyyy'T",
    "Error parsing [format] on field [d]: Invalid format: [yyyy'T]: Pattern ends with an incomplete string literal: yyyy'T"
)]
fn invalid_date_patterns_are_illegal_arguments(#[case] format: &str, #[case] reason: &str) {
    let value = json!({"properties": {"d": {"type": "date", "format": format}}});
    let err = Mappings::parse(&value).expect_err("refused format");
    assert_eq!(err.kind, ErrorKind::IllegalArgumentException, "{format}");
    assert_eq!(err.reason, reason);
}

#[test]
fn detection_settings_are_shown_only_when_given() {
    let given = json!({
        "dynamic_date_formats": ["MM/dd/yyyy"], "date_detection": false, "numeric_detection": true,
    });
    assert_eq!(parsed(&given).render(), given);
    assert_eq!(parsed(&json!({})).render(), json!({}));
}

#[rstest]
#[case::strings(json!({"date_detection": "false", "numeric_detection": "true"}), json!({"date_detection": false, "numeric_detection": true}))]
#[case::older_name(json!({"date_formats": ["MM/dd/yyyy"]}), json!({"dynamic_date_formats": ["MM/dd/yyyy"]}))]
#[case::one_format(json!({"dynamic_date_formats": "MM/dd/yyyy"}), json!({"dynamic_date_formats": ["MM/dd/yyyy"]}))]
#[case::none(json!({"dynamic_date_formats": "none"}), json!({"dynamic_date_formats": []}))]
fn detection_settings_are_read_as_opensearch_reads_them(
    #[case] given: Value,
    #[case] shown: Value,
) {
    assert_eq!(parsed(&given).render(), shown);
}

#[rstest]
#[case::not_boolean(json!({"numeric_detection": "yes"}), ErrorKind::IllegalArgumentException, "Could not convert [numeric_detection] to boolean")]
#[case::epoch(json!({"dynamic_date_formats": ["epoch_millis"]}), ErrorKind::MapperParsingException, "Epoch [epoch_millis] is not supported as dynamic date format")]
#[case::invalid(json!({"dynamic_date_formats": ["yyyy-bb"]}), ErrorKind::IllegalArgumentException, "Invalid format: [yyyy-bb]: Unknown pattern letter: b")]
#[case::unsupported(json!({"dynamic_date_formats": ["yyyy B"]}), ErrorKind::MapperParsingException, "dynamic date format [yyyy B] is not supported by Edgewit")]
fn bad_detection_settings_are_refused(
    #[case] given: Value,
    #[case] kind: ErrorKind,
    #[case] reason: &str,
) {
    let err = Mappings::parse(&given).expect_err("refused");
    assert_eq!((err.kind, err.reason.as_str()), (kind, reason));
}

#[test]
fn put_mapping_changes_only_the_detection_settings_it_names() {
    let mut mappings = parsed(&json!({"date_detection": false, "numeric_detection": false}));
    let update = MappingUpdate::parse(&json!({"numeric_detection": true})).unwrap();
    mappings.merge(&update).unwrap();
    assert_eq!(
        mappings.render(),
        json!({"date_detection": false, "numeric_detection": true})
    );
}

#[test]
fn a_date_print_format_is_kept_and_shown() {
    let field =
        json!({"type": "date", "format": "yyyy/MM/dd||epoch_millis", "print_format": "yyyy/MM/dd"});
    let mappings = parsed(&json!({"properties": {"d": field}}));
    assert_eq!(mappings.render()["properties"]["d"], field);
}

/// The field's own parameter goes before the index's setting.
#[test]
fn a_field_says_whether_it_skips_what_does_not_fit() {
    let mut mappings = parsed(&json!({"properties": {
        "yes": {"type": "long", "ignore_malformed": true},
        "no": {"type": "date", "ignore_malformed": "false"},
        "unsaid": {"type": "ip"}
    }}));
    let skips =
        |mappings: &Mappings| ["yes", "no", "unsaid"].map(|path| mappings.skips_malformed(path));
    assert_eq!(skips(&mappings), [true, false, false]);
    assert!(mappings.may_skip_malformed());

    mappings.skips.malformed = true;
    assert_eq!(skips(&mappings), [true, false, true]);

    let mut strict =
        parsed(&json!({"properties": {"no": {"type": "long", "ignore_malformed": false}}}));
    assert!(!strict.may_skip_malformed());
    strict.skips.malformed = true;
    assert!(strict.may_skip_malformed());
}

#[test]
fn an_update_that_does_not_mention_ignore_malformed_forgets_it() {
    let field = |field: Value| MappingUpdate::parse(&json!({"properties": {"n": field}})).unwrap();
    let mut mappings =
        parsed(&json!({"properties": {"n": {"type": "long", "ignore_malformed": true}}}));

    mappings.merge(&field(json!({"type": "long"}))).unwrap();
    assert!(!mappings.skips_malformed("n"));

    mappings
        .merge(&field(json!({"type": "long", "ignore_malformed": true})))
        .unwrap();
    assert!(mappings.skips_malformed("n"));
}

#[rstest]
#[case::metadata_field(json!({"_ignored": {"type": "keyword"}}), "Field [_ignored] is defined more than once")]
#[case::metadata_object(json!({"a": {"type": "long"}, "_id": {"type": "object"}}), "Field [_id] is defined both as an object and a field")]
#[case::not_a_flag(json!({"n": {"type": "long", "ignore_malformed": 1}}), "Failed to parse value [1] as only [true] or [false] are allowed.")]
#[case::null(json!({"n": {"type": "long", "ignore_malformed": null}}), "[ignore_malformed] on mapper [n] of type [long] must not have a [null] value")]
#[case::keyword(json!({"k": {"type": "keyword", "ignore_malformed": true}}), "unknown parameter [ignore_malformed] on mapper [k] of type [keyword]")]
#[case::flag(json!({"b": {"type": "boolean", "ignore_malformed": true}}), "unknown parameter [ignore_malformed] on mapper [b] of type [boolean]")]
#[case::point(json!({"g": {"type": "geo_point", "ignore_malformed": null}}), "Could not convert [g.ignore_malformed] to boolean")]
#[case::objects(json!({"o": {"type": "object", "dynamic": false, "a": {"b": [1]}, "c": "d"}}), "Mapping definition for [o] has unsupported parameters:  [a : {b=[1]}] [c : d]")]
fn a_parameter_or_a_name_is_refused(#[case] properties: Value, #[case] reason: &str) {
    let error = Mappings::parse(&json!({"properties": properties})).unwrap_err();

    assert_eq!(error.reason, reason);
}

#[rstest]
#[case::number(json!(100), json!(100.0))]
#[case::text(json!("2.5"), json!(2.5))]
fn a_scaled_float_shows_its_factor(#[case] factor: Value, #[case] shown: Value) {
    let field = |factor: Value| json!({"type": "scaled_float", "scaling_factor": factor});
    let mappings = parsed(&json!({"properties": {"f": field(factor)}}));
    assert_eq!(mappings.render()["properties"]["f"], field(shown));
}

#[rstest]
#[case::missing(json!({}), "Field [scaling_factor] is required")]
#[case::zero(json!({"scaling_factor": 0}), "[scaling_factor] must be a positive number, got [0.0]")]
#[case::no_number(json!({"scaling_factor": "ten"}), "For input string: \"ten\"")]
#[case::null(
    json!({"scaling_factor": null}),
    "[scaling_factor] on mapper [f] of type [scaled_float] must not have a [null] value"
)]
fn a_scaled_float_needs_a_factor(#[case] mut field: Value, #[case] reason: &str) {
    field["type"] = "scaled_float".into();
    let error = Mappings::parse(&json!({"properties": {"f": field}})).unwrap_err();
    assert_eq!(error.reason, reason);
}
