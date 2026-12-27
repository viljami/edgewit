//! The documents and errors are those of OpenSearch 3.10.1.

use rstest::rstest;
use serde_json::{Value, json};

use super::{super::tests::document, wrong_name};
use crate::{
    error::{ErrorKind, IndexError},
    ingest::{
        Pipeline,
        geo::Databases,
        models::{Models, Wish},
        processor::Env,
    },
};

/// What the datasource `d` knows of `address`.
fn place(address: &str) -> Value {
    match address {
        "1.1.1.1" => json!({"country": "AU", "city": "Brisbane"}),
        "8.8.8.8" => json!({"country": "US"}),
        "2001:db8::1" => json!({"city": "Far"}),
        "5.5.5.5" => json!(false),
        _ => Value::Null,
    }
}

/// `source` after `ip2geo` with `options`, of which `answer` gives what is asked for.
fn run(
    options: &Value,
    source: &Value,
    answer: fn(&str) -> Result<Value, IndexError>,
) -> Result<Value, String> {
    let mut processor = json!({"field": "ip", "datasource": "d"});
    for (name, value) in options.as_object().unwrap() {
        processor[name] = value.clone();
    }
    let pipeline = json!({"processors": [{"ip2geo": processor}]});
    let pipeline = Pipeline::parse("p", &pipeline, &Databases::default()).unwrap();
    let lookup = |_: &str| None;
    let mut models = Models::default();
    loop {
        let mut doc = document(source);
        let mut env = Env {
            models: Some(&mut models),
            ..Env::new(&lookup)
        };
        let ran = pipeline.run("p", &mut doc, &mut env);
        if !models.take_wait() {
            ran.map_err(|failure| failure.reason)?;
            let mut ctx = doc.ctx().clone();
            ctx.retain(|name, _| !name.starts_with('_'));
            return Ok(Value::Object(ctx));
        }
        for request in models.requests() {
            assert_eq!((request.model.as_str(), &request.wish), ("d", &Wish::Place));
            let places = request.texts.iter().map(|text| answer(text)).collect();
            models.answer(request, places);
        }
    }
}

fn found(options: &Value, source: &Value) -> Result<Value, String> {
    run(options, source, |address| Ok(place(address)))
}

#[rstest]
#[case::found(json!({}), json!("1.1.1.1"), Some(json!({"country": "AU", "city": "Brisbane"})))]
#[case::unknown(json!({}), json!("9.9.9.9"), None)]
#[case::written_otherwise(json!({}), json!("2001:DB8:0::1"), Some(json!({"city": "Far"})))]
#[case::null(json!({}), json!(null), None)]
#[case::properties(json!({"properties": ["city", "zone"]}), json!("1.1.1.1"), Some(json!({"city": "Brisbane"})))]
#[case::no_property(json!({"properties": ["city"]}), json!("8.8.8.8"), Some(json!({})))]
#[case::list(
    json!({}),
    json!(["1.1.1.1", "9.9.9.9", "8.8.8.8"]),
    Some(json!([{"country": "AU", "city": "Brisbane"}, {"country": "US"}]))
)]
#[case::list_of_one(json!({}), json!(["8.8.8.8"]), Some(json!([{"country": "US"}])))]
#[case::unknown_list(json!({}), json!(["9.9.9.9"]), None)]
#[case::empty_list(json!({}), json!([]), None)]
#[case::expired(json!({}), json!("5.5.5.5"), Some(json!({"error": "ip2geo_data_expired"})))]
fn a_document_gets_what_is_known(
    #[case] options: Value,
    #[case] ip: Value,
    #[case] known: Option<Value>,
) {
    let mut wanted = json!({"ip": ip});
    if let Some(known) = known {
        wanted["ip2geo"] = known;
    }
    assert_eq!(found(&options, &json!({"ip": ip})), Ok(wanted));
}

#[test]
fn the_target_can_be_named() {
    let made = found(&json!({"target_field": "a.b"}), &json!({"ip": "8.8.8.8"}));
    let wanted = json!({"ip": "8.8.8.8", "a": {"b": {"country": "US"}}});
    assert_eq!(made, Ok(wanted));
}

#[test]
fn a_missing_address_is_an_error_unless_ignored() {
    let why = "field [ip] not present as part of path [ip]".to_owned();
    assert_eq!(found(&json!({}), &json!({"a": 1})), Err(why));
    let ignored = found(&json!({"ignore_missing": true}), &json!({"a": 1}));
    assert_eq!(ignored, Ok(json!({"a": 1})));
}

#[rstest]
#[case::number(json!(3), "field [ip] should contain only string or array of strings")]
#[case::mixed(json!(["1.1.1.1", 3]), "array in field [ip] should only contain strings")]
#[case::word(json!("nope"), "'nope' is not an IP string literal.")]
#[case::network(json!(["1.1.1.0/24"]), "'1.1.1.0/24' is not an IP string literal.")]
fn what_is_no_address_is_refused(#[case] ip: Value, #[case] why: &str) {
    assert_eq!(found(&json!({}), &json!({"ip": ip})), Err(why.to_owned()));
}

#[test]
fn an_error_of_the_datasource_is_that_of_the_document() {
    let gone = |_: &str| {
        let why = "datasource does not exist";
        Err(IndexError::of(ErrorKind::IllegalStateException, why))
    };
    let ran = run(&json!({}), &json!({"ip": "1.1.1.1"}), gone);
    assert_eq!(ran, Err("datasource does not exist".to_owned()));
}

#[rstest]
#[case::good("geo-1.b_c", &[])]
#[case::blank(" ", &["datasource name must not be empty"])]
#[case::file("a b", &["datasource name must not contain the following characters [ , \", *, \\, <, |, ,, >, /, ?]"])]
#[case::many("_a#:", &[
    "datasource name must not contain '#'", "datasource name must not contain ':'",
    "datasource name must not start with '_', '-', or '+'",
])]
#[case::minus("-a", &["datasource name must not start with '_', '-', or '+'"])]
#[case::dot(".", &["datasource name must not be '.' or '..'"])]
#[case::dots("..", &["datasource name must not be '.' or '..'"])]
fn a_name_is_checked(#[case] name: &str, #[case] wrong: &[&str]) {
    assert_eq!(wrong_name(name), wrong);
}

#[test]
fn a_name_has_a_longest_length() {
    assert_eq!(wrong_name(&"é".repeat(63)), [""; 0]);
    let wrong = wrong_name(&"é".repeat(64));
    assert_eq!(wrong, ["datasource name is too long, (128 > 127)"]);
}

#[rstest]
#[case::no_field(json!({"datasource": "d"}), "[field] required property is missing")]
#[case::no_datasource(json!({"field": "ip"}), "[datasource] required property is missing")]
#[case::name(json!({"field": "ip", "datasource": "a:"}), "[datasource] datasource name must not contain ':'")]
fn a_wrong_option_is_refused(#[case] options: Value, #[case] why: &str) {
    let pipeline = json!({"processors": [{"ip2geo": options}]});
    let refused = Pipeline::parse("p", &pipeline, &Databases::default()).unwrap_err();
    assert_eq!(refused.reason, why);
}
