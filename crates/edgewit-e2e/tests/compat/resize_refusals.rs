//! The bodies, names and parameters that `_clone`, `_split` and `_shrink` refuse.

use rstest::rstest;
use serde_json::json;

use crate::{
    call::{call, refused},
    resize::{clean, source},
};

const SHARDS_1: &str = r#"{"settings": {"index.number_of_shards": 1}}"#;
const SHARDS_2: &str = r#"{"settings": {"index.number_of_shards": 2}}"#;
const SHARDS_6: &str = r#"{"settings": {"index.number_of_shards": 6}}"#;
const ILLEGAL: &str = "illegal_argument_exception";
const INVALID: &str = "action_request_validation_exception";
const CONTENT: &str = "x_content_parse_exception";

#[rstest]
#[case::split_without_shards(
    "_split",
    "",
    400,
    INVALID,
    "Validation Failed: 1: index.number_of_shards is required for split operations;"
)]
#[case::split_short_name(
    "_split",
    r#"{"settings": {"number_of_shards": 6}}"#,
    400,
    INVALID,
    "Validation Failed: 1: index.number_of_shards is required for split operations;"
)]
#[case::split_no_multiple(
    "_split",
    r#"{"settings": {"index.number_of_shards": 4}}"#,
    400,
    ILLEGAL,
    "the number of source shards [3] must be a factor of [4]"
)]
#[case::split_into_fewer(
    "_split",
    SHARDS_1,
    400,
    ILLEGAL,
    "the number of source shards [3] must be less that the number of target shards [1]"
)]
#[case::split_too_far(
    "_split",
    r#"{"settings": {"index.number_of_shards": 12}}"#,
    500,
    "illegal_state_exception",
    "the number of routing shards [6] must be a multiple of the target shards [12]"
)]
#[case::shrink_into_more(
    "_shrink",
    SHARDS_6,
    400,
    ILLEGAL,
    "the number of target shards [6] must be less that the number of source shards [3]"
)]
#[case::shrink_no_factor(
    "_shrink",
    SHARDS_2,
    400,
    ILLEGAL,
    "the number of source shards [3] must be a multiple of [2]"
)]
#[case::clone_into_more(
    "_clone",
    SHARDS_6,
    400,
    ILLEGAL,
    "the number of target shards (6) must be the same as the number of source shards (3)"
)]
#[case::routing_shards(
    "_clone",
    r#"{"settings": {"index.number_of_routing_shards": 6}}"#,
    400,
    ILLEGAL,
    "cannot provide index.number_of_routing_shards on resize"
)]
#[case::partition(
    "_clone",
    r#"{"settings": {"index.routing_partition_size": 2}}"#,
    400,
    INVALID,
    "Validation Failed: 1: cannot provide a routing partition size value when resizing an index;"
)]
#[case::read_only(
    "_clone",
    r#"{"settings": {"index.blocks.read_only": true}}"#,
    400,
    INVALID,
    "Validation Failed: 1: target index [{}] will be blocked by [index.blocks.read_only=true], this will disable \
     metadata writes and cause the shards to be unassigned;"
)]
#[case::shard_size_of_a_clone(
    "_clone",
    r#"{"max_shard_size": "5gb"}"#,
    400,
    INVALID,
    "Validation Failed: 1: Unsupported parameter [max_shard_size];"
)]
#[case::shard_size_and_shards(
    "_shrink",
    r#"{"max_shard_size": "5gb", "settings": {"index.number_of_shards": 1}}"#,
    400,
    INVALID,
    "Validation Failed: 1: Cannot set max_shard_size and index.number_of_shards at the same time!;"
)]
#[case::shard_size_zero(
    "_shrink",
    r#"{"max_shard_size": "0b"}"#,
    400,
    INVALID,
    "Validation Failed: 1: max_shard_size must be greater than 0;"
)]
#[case::shard_size_without_unit(
    "_shrink",
    r#"{"max_shard_size": "5"}"#,
    400,
    CONTENT,
    "[1:20] [resize_request] failed to parse field [max_shard_size]"
)]
#[case::shard_size_a_number(
    "_shrink",
    r#"{"max_shard_size": 5}"#,
    400,
    CONTENT,
    "[1:20] [resize_request] max_shard_size doesn't support values of type: VALUE_NUMBER"
)]
#[case::settings_a_number(
    "_clone",
    r#"{"settings": 3}"#,
    400,
    CONTENT,
    "[1:14] [resize_request] settings doesn't support values of type: VALUE_NUMBER"
)]
#[case::mappings(
    "_clone",
    r#"{"mappings": {}}"#,
    400,
    CONTENT,
    "[1:2] [resize_request] unknown field [mappings]"
)]
#[case::a_list(
    "_clone",
    "[]",
    400,
    CONTENT,
    "[1:1] [resize_request] Expected START_OBJECT but was: START_ARRAY"
)]
#[case::no_shards(
    "_clone",
    r#"{"settings": {"index.number_of_shards": 0}}"#,
    400,
    ILLEGAL,
    "Failed to parse value [0] for setting [index.number_of_shards] must be >= 1"
)]
#[case::unknown_setting(
    "_clone",
    r#"{"settings": {"index.bogus": 8}}"#,
    400,
    "settings_exception",
    "unknown setting [index.bogus] please check that any required plugins are installed, or check the breaking \
     changes documentation for removed settings"
)]
#[tokio::test]
async fn a_request_is_refused(
    #[case] action: &str,
    #[case] body: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let name = source(3, json!({"number_of_routing_shards": 6})).await;
    let target = format!("{name}-new");
    let body = (!body.is_empty()).then_some(body);
    let answer = refused("POST", &format!("/{name}/{action}/{target}"), body).await;
    let created = call("HEAD", &format!("/{target}"), None).await;
    clean(&[&name, &target]).await;
    let reason = reason.replace("{}", &target);
    assert_eq!(answer, (status, kind.to_owned(), reason));
    assert_eq!(created.0, 404);
}

#[rstest]
#[case::name(
    "{}/_clone/{}-NEW",
    400,
    "Invalid index name [{}-NEW], must be lowercase"
)]
#[case::an_alias(
    "{}/_clone/{}-al",
    400,
    "Invalid index name [{}-al], already exists as alias"
)]
#[case::parameter(
    "{}/_clone/{}-new?bogus=1",
    400,
    "request [/{}/_clone/{}-new] contains unrecognized parameter: [bogus]"
)]
#[case::settings_not_copied(
    "{}/_clone/{}-new?copy_settings=false",
    400,
    "parameter [copy_settings] can not be explicitly set to [false]"
)]
#[case::waiting(
    "{}/_clone/{}-new?wait_for_completion=maybe",
    400,
    "Failed to parse value [maybe] as only [true] or [false] are allowed."
)]
#[tokio::test]
async fn a_target_or_parameter_is_refused(
    #[case] path: &str,
    #[case] status: u16,
    #[case] reason: &str,
) {
    let name = source(1, json!({})).await;
    let path = format!("/{}", path.replace("{}", &name));
    let answer = refused("POST", &path, None).await;
    clean(&[&name]).await;
    assert_eq!((answer.0, answer.2), (status, reason.replace("{}", &name)));
}
