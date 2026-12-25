//! What `_rank_eval` refuses to read, with the errors that OpenSearch 3.10.1 gave.

use rstest::rstest;

use super::parse;
use crate::rank_eval::tests::shown;

#[rstest]
#[case::no_object(
    "[]",
    "x_content_parse_exception: [1:1] [rank_eval] Expected START_OBJECT but was: START_ARRAY"
)]
#[case::nothing("{}", "illegal_argument_exception: Required [requests, metric]")]
#[case::no_metric(r#"{"requests":[]}"#, "illegal_argument_exception: Required [metric]")]
#[case::no_requests(
    r#"{"metric":{"precision":{}}}"#,
    "illegal_argument_exception: Required [requests]"
)]
#[case::unknown(
    r#"{"x":1}"#,
    "x_content_parse_exception: [1:2] [rank_eval] unknown field [x]"
)]
#[case::null_requests(
    r#"{"requests":null,"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:13] [rank_eval] requests doesn't support values of type: VALUE_NULL"
)]
#[case::empty(
    r#"{"requests":[],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: Failed to build [rank_eval] after last required field arrived <- illegal_argument_exception: Cannot evaluate ranking if no search requests with rated results are provided. Seen: []"
)]
#[case::text_for_a_number(
    r#"{"max_concurrent_searches":"a"}"#,
    r#"x_content_parse_exception: [1:28] [rank_eval] failed to parse field [max_concurrent_searches] <- number_format_exception: For input string: "a""#
)]
#[case::no_id(
    r#"{"requests":[{"ratings":[],"request":{}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:40] [rank_eval] failed to parse field [requests] <- illegal_argument_exception: Required [id]"
)]
#[case::number_as_id(
    r#"{"requests":[{"id":5}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:20] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: [1:20] [request] id doesn't support values of type: VALUE_NUMBER"
)]
#[case::no_ratings(
    r#"{"requests":[{"id":"a"}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:23] [rank_eval] failed to parse field [requests] <- illegal_argument_exception: Required [ratings]"
)]
#[case::ratings_of_a_number(
    r#"{"requests":[{"id":"a","ratings":5}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:34] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: [1:34] [request] ratings doesn't support values of type: VALUE_NUMBER"
)]
#[case::one_rating(
    r#"{"requests":[{"id":"a","ratings":{}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:35] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: [1:35] [request] failed to parse field [ratings] <- illegal_argument_exception: Required [_index, _id, rating]"
)]
#[case::rating_without_a_document(
    r#"{"requests":[{"id":"a","ratings":[{"rating":1}]}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:46] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: [1:46] [request] failed to parse field [ratings] <- illegal_argument_exception: Required [_index, _id]"
)]
#[case::rating_unknown(
    r#"{"requests":[{"id":"a","ratings":[{"z":1}]}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:40] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: [1:40] [request] failed to parse field [ratings] <- x_content_parse_exception: [1:36] [rated_document] unknown field [z]"
)]
#[case::rated_twice(
    r#"{"requests":[{"id":"a","request":{},"ratings":[{"_index":"rk","_id":"1","rating":1},{"_index":"rk","_id":"1","rating":1}]}],"metric":{"precision":{}}}"#,
    r#"x_content_parse_exception: [1:122] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: Failed to build [request] after last required field arrived <- illegal_argument_exception: Found duplicate rated document key [{"_index":"rk","_id":"1"}] in evaluation request [a]"#
)]
#[case::request_unknown(
    r#"{"requests":[{"id":"a","y":1}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:28] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: [1:24] [request] unknown field [y]"
)]
#[case::no_search(
    r#"{"requests":[{"id":"a","ratings":[]}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:36] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: Failed to build [request] after last required field arrived <- illegal_argument_exception: Need to set at least test request or test request template parameters."
)]
#[case::search_as_a_list(
    r#"{"requests":[{"id":"a","request":[]}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:34] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: [1:34] [request] request doesn't support values of type: START_ARRAY"
)]
#[case::params_as_a_list(
    r#"{"requests":[{"id":"a","params":[]}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:33] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: [1:33] [request] params doesn't support values of type: START_ARRAY"
)]
#[case::unknown_key_of_a_search(
    r#"{"requests":[{"id":"a","request":{"nope":{}}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:42] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: [1:42] [request] failed to parse field [request] <- parsing_exception: Unknown key for a START_OBJECT in [nope]."
)]
#[case::number_for_fields(
    r#"{"requests":[{"id":"a","summary_fields":5}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:41] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: [1:41] [request] summary_fields doesn't support values of type: VALUE_NUMBER"
)]
#[case::suggest(
    r#"{"requests":[{"id":"a","ratings":[],"request":{"suggest":{"s":{"text":"a","term":{"field":"t"}}}}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:98] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: Failed to build [request] after last required field arrived <- illegal_argument_exception: Query in rated requests should not contain a suggest section."
)]
#[case::aggs(
    r#"{"requests":[{"id":"a","ratings":[],"request":{"aggs":{"s":{"max":{"field":"n"}}}}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:83] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: Failed to build [request] after last required field arrived <- illegal_argument_exception: Query in rated requests should not contain aggregations."
)]
#[case::aggregations(
    r#"{"requests":[{"id":"a","ratings":[],"request":{"aggregations":{"s":{"max":{"field":"n"}}}}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:91] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: Failed to build [request] after last required field arrived <- illegal_argument_exception: Query in rated requests should not contain aggregations."
)]
#[case::highlight(
    r#"{"requests":[{"id":"a","ratings":[],"request":{"highlight":{"fields":{"t":{}}}}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:80] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: Failed to build [request] after last required field arrived <- illegal_argument_exception: Query in rated requests should not contain a highlighter section."
)]
#[case::explain(
    r#"{"requests":[{"id":"a","ratings":[],"request":{"explain":true}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:63] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: Failed to build [request] after last required field arrived <- illegal_argument_exception: Query in rated requests should not use explain."
)]
#[case::profile(
    r#"{"requests":[{"id":"a","ratings":[],"request":{"profile":true}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:63] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: Failed to build [request] after last required field arrived <- illegal_argument_exception: Query in rated requests should not use profile."
)]
#[case::params_without_a_template(
    r#"{"requests":[{"id":"a","ratings":[],"params":{"w":1}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:53] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: Failed to build [request] after last required field arrived <- illegal_argument_exception: If template parameters are supplied need to set id of template to apply them to too."
)]
#[case::template_without_params(
    r#"{"requests":[{"id":"a","ratings":[],"template_id":"t"}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:54] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: Failed to build [request] after last required field arrived <- illegal_argument_exception: Need to set at least test request or test request template parameters."
)]
#[case::search_and_template(
    r#"{"requests":[{"id":"a","ratings":[],"template_id":"t","request":{}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:67] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: Failed to build [request] after last required field arrived <- illegal_argument_exception: Ambiguous rated request: Set both, verbatim test request and test request template parameters."
)]
#[case::search_and_params(
    r#"{"requests":[{"id":"a","ratings":[],"params":{"w":1},"request":{}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:66] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: Failed to build [request] after last required field arrived <- illegal_argument_exception: Ambiguous rated request: Set both, verbatim test request and test request template parameters."
)]
#[case::every_part(
    r#"{"requests":[{"id":"a","ratings":[],"template_id":"t","params":{"w":1},"request":{}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:83] [rank_eval] failed to parse field [requests] <- x_content_parse_exception: [1:83] [request] failed to parse field [request] <- x_content_parse_exception: Failed to build [request] after last required field arrived <- illegal_argument_exception: Ambiguous rated request: Set both, verbatim test request and test request template parameters."
)]
#[case::no_templates(
    r#"{"requests":[{"id":"a","ratings":[],"template_id":"t","params":{"w":1}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: Failed to build [rank_eval] after last required field arrived <- illegal_state_exception: Cannot evaluate ranking if neither template nor evaluation request is provided. Seen for request id: a"
)]
#[case::empty_templates(
    r#"{"templates":[],"requests":[{"id":"a","ratings":[],"template_id":"t","params":{"w":1}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:113] [rank_eval] failed to parse field [metric] <- x_content_parse_exception: Failed to build [rank_eval] after last required field arrived <- illegal_state_exception: Cannot evaluate ranking if neither template nor evaluation request is provided. Seen for request id: a"
)]
#[case::metric_as_a_list(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":[]}"#,
    "x_content_parse_exception: [1:61] [rank_eval] metric doesn't support values of type: START_ARRAY"
)]
#[case::no_name(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{}}"#,
    "x_content_parse_exception: [1:62] [rank_eval] failed to parse field [metric] <- parsing_exception: Failed to parse object: expecting token of type [FIELD_NAME] but found [END_OBJECT]"
)]
#[case::no_such_metric(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"map":{}}}"#,
    "x_content_parse_exception: [1:62] [rank_eval] failed to parse field [metric] <- named_object_not_found_exception: [1:62] unknown field [map]"
)]
#[case::two_metrics(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"dcg":{},"recall":{}}}"#,
    "x_content_parse_exception: [1:71] [rank_eval] failed to parse field [metric] <- parsing_exception: Failed to parse object: expecting token of type [END_OBJECT] but found [FIELD_NAME]"
)]
#[case::metric_of_a_list(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"dcg":[]}}"#,
    "x_content_parse_exception: [1:68] [rank_eval] failed to parse field [metric] <- x_content_parse_exception: [1:68] [dcg] Expected START_OBJECT but was: START_ARRAY"
)]
#[case::k_of_zero(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"precision":{"k":0}}}"#,
    "x_content_parse_exception: [1:80] [rank_eval] failed to parse field [metric] <- x_content_parse_exception: Failed to build [precision] after last required field arrived <- illegal_argument_exception: Window size k must be positive."
)]
#[case::threshold_below_zero(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"recall":{"k":-1,"relevant_rating_threshold":-1}}}"#,
    "x_content_parse_exception: [1:107] [rank_eval] failed to parse field [metric] <- x_content_parse_exception: [1:107] [recall] failed to parse field [relevant_rating_threshold] <- x_content_parse_exception: Failed to build [recall] after last required field arrived <- illegal_argument_exception: Relevant rating threshold for precision must be positive integer."
)]
#[case::reciprocal_rank(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"mean_reciprocal_rank":{"k":0}}}"#,
    "x_content_parse_exception: [1:91] [rank_eval] failed to parse field [metric] <- x_content_parse_exception: Failed to build [reciprocal_rank] after last required field arrived <- illegal_argument_exception: Window size k must be positive."
)]
#[case::k_as_text(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"precision":{"k":"x"}}}"#,
    r#"x_content_parse_exception: [1:79] [rank_eval] failed to parse field [metric] <- x_content_parse_exception: [1:79] [precision] failed to parse field [k] <- number_format_exception: For input string: "x""#
)]
#[case::flag_as_text(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"dcg":{"normalize":"x"}}}"#,
    "x_content_parse_exception: [1:81] [rank_eval] failed to parse field [metric] <- x_content_parse_exception: [1:81] [dcg] failed to parse field [normalize] <- illegal_argument_exception: Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::parameter_of_another(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"recall":{"ignore_unlabeled":true}}}"#,
    "x_content_parse_exception: [1:91] [rank_eval] failed to parse field [metric] <- x_content_parse_exception: [1:72] [recall] unknown field [ignore_unlabeled]"
)]
#[case::no_maximum(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"expected_reciprocal_rank":{}}}"#,
    "x_content_parse_exception: [1:90] [rank_eval] failed to parse field [metric] <- illegal_argument_exception: Required [maximum_relevance]"
)]
#[case::unknown_to_expected(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"expected_reciprocal_rank":{"x":1}}}"#,
    "x_content_parse_exception: [1:94] [rank_eval] failed to parse field [metric] <- x_content_parse_exception: [1:90] [dcg] unknown field [x]"
)]
#[case::template_without_an_id(
    r#"{"templates":[{"template":{"source":"{}"}}],"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:42] [rank_eval] failed to parse field [templates] <- illegal_argument_exception: Required [id]"
)]
#[case::template_as_text(
    r#"{"templates":[{"id":"t","template":"{}"}],"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:36] [rank_eval] failed to parse field [templates] <- x_content_parse_exception: [1:36] [script_with_id] template doesn't support values of type: VALUE_STRING"
)]
#[case::template_unknown(
    r#"{"templates":[{"id":"t","x":1}],"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:29] [rank_eval] failed to parse field [templates] <- x_content_parse_exception: [1:25] [script_with_id] unknown field [x]"
)]
#[case::empty_template(
    r#"{"templates":[{"id":"t","template":{}}],"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:37] [rank_eval] failed to parse field [templates] <- x_content_parse_exception: [1:37] [script_with_id] failed to parse field [template] <- illegal_argument_exception: must specify either [source] for an inline script or [id] for a stored script"
)]
#[case::script_unknown(
    r#"{"templates":[{"id":"t","template":{"nope":1}}],"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:44] [rank_eval] failed to parse field [templates] <- x_content_parse_exception: [1:44] [script_with_id] failed to parse field [template] <- x_content_parse_exception: [1:37] [script] unknown field [nope]"
)]
#[case::two_sources(
    r#"{"templates":[{"id":"t","template":{"id":"a","source":"{}"}}],"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:55] [rank_eval] failed to parse field [templates] <- x_content_parse_exception: [1:55] [script_with_id] failed to parse field [template] <- x_content_parse_exception: [1:55] [script] failed to parse field [source] <- illegal_argument_exception: must only use one of [source, id] when specifying a script"
)]
#[case::stored_with_a_language(
    r#"{"templates":[{"id":"t","template":{"id":"a","lang":"mustache"}}],"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:63] [rank_eval] failed to parse field [templates] <- x_content_parse_exception: [1:63] [script_with_id] failed to parse field [template] <- illegal_argument_exception: illegally specified <lang> for a stored script"
)]
#[case::source_of_a_number(
    r#"{"templates":[{"id":"t","template":{"source":5}}],"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"precision":{}}}"#,
    "x_content_parse_exception: [1:46] [rank_eval] failed to parse field [templates] <- x_content_parse_exception: [1:46] [script_with_id] failed to parse field [template] <- x_content_parse_exception: [1:46] [script] source doesn't support values of type: VALUE_NUMBER"
)]
fn a_body_is_refused_as_by_opensearch(#[case] body: &str, #[case] error: &str) {
    assert_eq!(shown(&parse(body).unwrap_err()), error);
}
