//! `Processors`, and what else only scripts of ingest pipelines have. What it does is not for the language to know: whoever
//! runs the script does it ([`Limits::help`](crate::run::Limits)).

use super::{Done, Listed};
use crate::{
    fault::thrown,
    run::{Run, is_a},
    types::Type,
    value::Value,
};

pub(super) const CLASSES: &[Listed] = &[Listed {
    name: "org.opensearch.ingest.common.Processors",
    within: Some("ingest"),
    has: &[
        ("static long bytes(String)", |run, of| run.help("bytes", of)),
        ("static String lowercase(String)", |run, of| {
            run.help("lowercase", of)
        }),
        ("static String uppercase(String)", |run, of| {
            run.help("uppercase", of)
        }),
        ("static def json(Object)", |run, of| run.help("json", of)),
        ("static void json(Map,String)", json_into),
        ("static String urlDecode(String)", |run, of| {
            run.help("urlDecode", of)
        }),
    ],
    ..Listed::PLAIN
}];

/// Puts what the JSON text at a key of a map says into that map.
fn json_into(run: &mut Run<'_>, of: &[Value]) -> Done {
    let [map, key] = of else {
        return Ok(Value::Null);
    };
    let text = run.dynamic(map, "get", vec![key.clone()])?;
    let read = run.help("json", &[text])?;
    if !is_a(&read, &Type::class("Map")) {
        let why = "cannot add non-map fields to root of document";
        return Err(thrown("IllegalArgumentException", why));
    }
    run.dynamic(map, "putAll", vec![read])
}
