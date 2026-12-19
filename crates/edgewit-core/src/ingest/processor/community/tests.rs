//! `community_id`, with IDs OpenSearch 3.10.1 computed.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::{refusal, run};

fn fields(extra: &Value) -> Value {
    let mut options = json!({"source_ip_field": "s", "destination_ip_field": "d", "source_port_field": "sp",
        "destination_port_field": "dp", "protocol_field": "p", "icmp_type_field": "it", "icmp_code_field": "ic"});
    for (key, value) in extra.as_object().into_iter().flatten() {
        options[key] = value.clone();
    }
    options
}

#[rstest]
#[case(json!({"iana_protocol_number_field": "n"}),
    json!({"s": "66.35.250.204", "d": "128.232.110.120", "sp": 80, "dp": 34855, "n": 6}), Ok("1:LQU9qZlK+B5F3KDmev6m5PMibrg="))]
#[case(json!({"seed": 123}), json!({"s": "128.232.110.120", "d": "66.35.250.204", "sp": 34855, "dp": 80, "p": "TCP"}),
    Ok("1:hTSGlFQnR58UCk+NfKRZzA32dPg="))]
#[case(json!({}), json!({"s": "192.168.0.89", "d": "192.168.0.1", "it": 8, "ic": 0, "p": "icmp"}), Ok("1:X0snYXpgwiv9TZtqg64sgzUn6Dk="))]
#[case(json!({}), json!({"s": "192.168.0.89", "d": "192.168.0.1", "it": 3, "ic": 1, "p": "icmp"}), Ok("1:LXCfhMUFbYXe+CEMrQuZCbiLY3o="))]
#[case(json!({}), json!({"s": "fe80::200:86ff:fe05:80da", "d": "fe80::260:97ff:fe07:69ea", "it": 135, "ic": 0, "p": "ipv6-icmp"}),
    Ok("1:dGHyGvjMfljg6Bppwm3bg0LO8TY="))]
#[case(json!({}), json!({"s": "1.2.3.4", "d": "5.6.7.8", "p": "gre"}), Err("unsupported protocol [gre]"))]
#[case(json!({"iana_protocol_number_field": "n"}), json!({"s": "1.2.3.4", "d": "5.6.7.8", "n": 300}),
    Err("unsupported iana protocol number [300]"))]
#[case(json!({}), json!({"s": "x", "d": "5.6.7.8", "p": "tcp"}), Err("ip address [x] in the field [s] is not a valid ipv4/ipv6 address"))]
#[case(json!({}), json!({"d": "5.6.7.8", "p": "udp"}), Err("ip address in the field [s] is null or empty"))]
#[case(json!({}), json!({"s": "1.2.3.4", "d": "::1", "it": 3, "ic": 1, "p": "icmp"}), Err("source ip and destination ip must have same format"))]
#[case(json!({}), json!({"s": "1.2.3.4", "d": "5.6.7.8", "p": "udp", "sp": 64000, "dp": 1}),
    Err("both source port and destination port must be between 0 and 65535, but port in the field path [sp] is [64000]"))]
#[case(json!({}), json!({"s": "1.2.3.4", "d": "5.6.7.8", "p": "udp", "sp": "80", "dp": 1}),
    Err("field [sp] of type [java.lang.String] cannot be cast to [java.lang.Integer]"))]
#[case(json!({}), json!({"s": "1.2.3.4", "d": "5.6.7.8", "p": "udp", "dp": 1}),
    Err("both source port and destination port cannot be null, but port in the field path [sp] is null"))]
#[case(json!({"icmp_code_field": null}), json!({"s": "1.2.3.4", "d": "1.1.1.1", "it": 3, "p": "icmp"}),
    Err("icmp message code field path cannot be null nor empty"))]
#[case(json!({"protocol_field": null}), json!({"s": "1.2.3.4", "d": "1.1.1.1"}),
    Err("cannot resolve protocol by neither iana protocol number field [null] nor protocol name field [null]"))]
fn community_ids_match_opensearch(
    #[case] extra: Value,
    #[case] source: Value,
    #[case] expected: Result<&str, &str>,
) {
    let out = run(&json!({"community_id": fields(&extra)}), &source)
        .map(|out| out["community_id"].as_str().unwrap_or_default().to_owned());
    assert_eq!(out, expected.map(str::to_owned).map_err(str::to_owned));
}

#[test]
fn a_missing_protocol_is_skipped_with_ignore_missing() {
    let out = run(
        &json!({"community_id": fields(&json!({"ignore_missing": true}))}),
        &json!({"d": "5.6.7.8"}),
    );
    assert_eq!(out, Ok(json!({"d": "5.6.7.8"})));
}

#[test]
fn a_seed_out_of_range_is_refused() {
    assert_eq!(
        refusal(&json!({"community_id": fields(&json!({"seed": 70000}))})),
        "[seed] seed must be between 0 and 65535"
    );
}
