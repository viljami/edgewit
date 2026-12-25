//! Numbers, dates, addresses and booleans, as OpenSearch 3.10.1 shows them.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    json_tree,
    mapping::Mappings,
    search::{describe::describe, query},
};

fn shown(body: &Value) -> String {
    let mappings = Mappings::parse(&json!({"properties": {
            "t": {"type": "text"},
            "u": {"type": "text", "norms": false},
            "m": {"type": "match_only_text"},
            "k": {"type": "keyword"},
            "byte": {"type": "byte"},
            "long": {"type": "long"},
            "unsigned": {"type": "unsigned_long"},
            "float": {"type": "float"},
            "half": {"type": "half_float"},
            "double": {"type": "double"},
            "scaled": {"type": "scaled_float", "scaling_factor": 100},
            "flag": {"type": "boolean"},
            "date": {"type": "date"},
            "nanos": {"type": "date_nanos"},
            "ip": {"type": "ip"},
            "wild": {"type": "wildcard"},
            "points": {"type": "integer", "doc_values": false},
            "address": {"type": "ip", "doc_values": false},
            "column": {"type": "short", "index": false},
            "word": {"type": "keyword", "index": false},
            "object": {"properties": {"a": {"type": "text"}, "b": {"type": "long", "doc_values": false}}}
        }})).expect("mappings");
    let node = json_tree::parse(&body.to_string()).expect("json");
    describe(&query::parse(&node).expect("query"), &mappings)
}

#[rstest]
#[case(json!({"range":{"byte":{"gt":1.5,"lt":9.5}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=byte:[2 TO 9], dvQuery=byte:[2 TO 9]), approximationQuery=Approximate(byte:[2 TO 9]))")]
#[case(json!({"range":{"byte":{"gte":-1.5,"lte":-0.5}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=byte:[-1 TO -1], dvQuery=byte:[-1 TO -1]), approximationQuery=Approximate(byte:[-1 TO -1]))")]
#[case(json!({"range":{"byte":{}}}), "ConstantScore(FieldExistsQuery [field=byte])")]
#[case(json!({"range":{"long":{"boost":2,"gte":1}}}), "(ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=long:[1 TO 9223372036854775807], dvQuery=long:[1 TO 9223372036854775807]), approximationQuery=Approximate(long:[1 TO 9223372036854775807])))^2.0")]
#[case(json!({"range":{"long":{"gt":9_223_372_036_854_775_807_i64}}}), r#"MatchNoDocsQuery("")"#)]
#[case(json!({"range":{"long":{"gt":9}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=long:[10 TO 9223372036854775807], dvQuery=long:[10 TO 9223372036854775807]), approximationQuery=Approximate(long:[10 TO 9223372036854775807]))")]
#[case(json!({"range":{"scaled":{"gt":1.239,"lt":2.001}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=scaled:[125 TO 199], dvQuery=scaled:[125 TO 199]), approximationQuery=Approximate(scaled:[125 TO 199]))")]
#[case(json!({"range":{"unsigned":{"gt":1}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=unsigned:[2 TO 18446744073709551615], dvQuery=unsigned:[2 TO 18446744073709551615]), approximationQuery=Approximate(unsigned:[2 TO 18446744073709551615]))")]
#[case(json!({"term":{"byte":5.5}}), r#"MatchNoDocsQuery("Value [5.5] has a decimal part")"#)]
#[case(json!({"term":{"byte":500}}), "IndexOrDocValuesQuery(indexQuery=byte:[500 TO 500], dvQuery=byte:[500 TO 500])")]
#[case(json!({"term":{"byte":5}}), "IndexOrDocValuesQuery(indexQuery=byte:[5 TO 5], dvQuery=byte:[5 TO 5])")]
#[case(json!({"term":{"long":-7}}), "IndexOrDocValuesQuery(indexQuery=long:[-7 TO -7], dvQuery=long:[-7 TO -7])")]
#[case(json!({"term":{"scaled":1.239}}), "IndexOrDocValuesQuery(indexQuery=scaled:[124 TO 124], dvQuery=scaled:[124 TO 124])")]
#[case(json!({"term":{"unsigned":18_446_744_073_709_551_615_u64}}), "IndexOrDocValuesQuery(indexQuery=unsigned:[18446744073709551615 TO 18446744073709551615], dvQuery=unsigned:[18446744073709551615 TO 18446744073709551615])")]
#[case(json!({"terms":{"byte":[5.5,3]}}), "IndexOrDocValuesQuery(indexQuery=byte:{3}, dvQuery=byte: [3])")]
#[case(json!({"terms":{"byte":[5.5]}}), r#"MatchNoDocsQuery("All values have a decimal part")"#)]
#[case(json!({"terms":{"long":[20,15,1,5,20]}}), "IndexOrDocValuesQuery(indexQuery=long:{1 5 15 20}, dvQuery=long: [1, 20, 5, 15])")]
#[case(json!({"terms":{"scaled":[1.5,2]}}), "IndexOrDocValuesQuery(indexQuery=scaled:{150 200}, dvQuery=scaled: [200, 150])")]
#[case(json!({"terms":{"unsigned":[5,3]}}), "IndexOrDocValuesQuery(indexQuery=unsigned:{3 5}, dvQuery=: [5, 3])")]
fn numbers(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(shown(&body), expected);
}

#[rstest]
#[case(json!({"range":{"double":{"gt":0.1,"lt":0.3}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=double:[0.10000000000000002 TO 0.29999999999999993], dvQuery=double:[4591870180066957723 TO 4599075939470750514]), approximationQuery=Approximate(double:[0.10000000000000002 TO 0.29999999999999993]))")]
#[case(json!({"range":{"float":{"gt":1.1}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=float:[1.1000001 TO Infinity], dvQuery=float:[1066192078 TO 2139095040]), approximationQuery=Approximate(float:[1.1000001 TO Infinity]))")]
#[case(json!({"range":{"float":{"gte":-0.1,"lt":0}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=float:[-0.1 TO -0.0], dvQuery=float:[-1036831950 TO -1]), approximationQuery=Approximate(float:[-0.1 TO -0.0]))")]
#[case(json!({"range":{"half":{"gt":-2,"lt":0}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=half:[-1.9990234 TO -0.0], dvQuery=half:[-16384 TO -1]), approximationQuery=Approximate(half:[-1.9990234 TO -0.0]))")]
#[case(json!({"range":{"half":{"gt":0}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=half:[5.9604645E-8 TO Infinity], dvQuery=half:[1 TO 31744]), approximationQuery=Approximate(half:[5.9604645E-8 TO Infinity]))")]
#[case(json!({"range":{"half":{"lt":3}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=half:[-Infinity TO 2.9980469], dvQuery=half:[-31745 TO 16895]), approximationQuery=Approximate(half:[-Infinity TO 2.9980469]))")]
#[case(json!({"term":{"double":-0.5}}), "IndexOrDocValuesQuery(indexQuery=double:[-0.5 TO -0.5], dvQuery=double:[-4602678819172646913 TO -4602678819172646913])")]
#[case(json!({"term":{"double":1e+21}}), "IndexOrDocValuesQuery(indexQuery=double:[1.0E21 TO 1.0E21], dvQuery=double:[4921056587992461136 TO 4921056587992461136])")]
#[case(json!({"term":{"float":1.1}}), "IndexOrDocValuesQuery(indexQuery=float:[1.1 TO 1.1], dvQuery=float:[1066192077 TO 1066192077])")]
#[case(json!({"term":{"float":16_777_216}}), "IndexOrDocValuesQuery(indexQuery=float:[1.6777216E7 TO 1.6777216E7], dvQuery=float:[1266679808 TO 1266679808])")]
#[case(json!({"term":{"half":-2}}), "IndexOrDocValuesQuery(indexQuery=half:[-2.0 TO -2.0], dvQuery=half:[-16385 TO -16385])")]
#[case(json!({"term":{"half":0.1}}), "IndexOrDocValuesQuery(indexQuery=half:[0.099975586 TO 0.099975586], dvQuery=half:[11878 TO 11878])")]
#[case(json!({"terms":{"float":[1.1,2]}}), "IndexOrDocValuesQuery(indexQuery=float:{1.1 2.0}, dvQuery=float: [1073741824, 1066192077])")]
#[case(json!({"terms":{"half":[65_504]}}), "IndexOrDocValuesQuery(indexQuery=half:{65504.0}, dvQuery=half: [31743])")]
fn fractions(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(shown(&body), expected);
}

#[rstest]
#[case(json!({"range":{"flag":{"gt":false,"lt":true}}}), r#"MatchNoDocsQuery("")"#)]
#[case(json!({"range":{"flag":{"gt":false}}}), "flag:T")]
#[case(json!({"range":{"flag":{"gte":false}}}), "FieldExistsQuery [field=flag]")]
#[case(json!({"range":{"flag":{"lt":true}}}), "flag:F")]
#[case(json!({"range":{"flag":{"lte":false}}}), "flag:F")]
#[case(json!({"range":{"flag":{}}}), "ConstantScore(FieldExistsQuery [field=flag])")]
#[case(json!({"term":{"flag":"false"}}), "flag:F")]
#[case(json!({"term":{"flag":true}}), "flag:T")]
#[case(json!({"terms":{"flag":[true,false]}}), "FieldExistsQuery [field=flag]")]
#[case(json!({"terms":{"flag":[true,true]}}), "flag:T")]
fn flags(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(shown(&body), expected);
}

#[rstest]
#[case(json!({"range":{"date":{"format":"yyyy","gte":"2020","lt":"2021"}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=date:[1577836800000 TO 1609459199999], dvQuery=date:[1577836800000 TO 1609459199999]), approximationQuery=Approximate(date:[1577836800000 TO 1609459199999]))")]
#[case(json!({"range":{"date":{"gt":"2020||/M","lte":"2021||/M"}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=date:[1580515200000 TO 1612137599999], dvQuery=date:[1580515200000 TO 1612137599999]), approximationQuery=Approximate(date:[1580515200000 TO 1612137599999]))")]
#[case(json!({"range":{"date":{"gte":"2020-01-01","time_zone":"+02:00"}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=date:[1577829600000 TO 9223372036854775807], dvQuery=date:[1577829600000 TO 9223372036854775807]), approximationQuery=Approximate(date:[1577829600000 TO 9223372036854775807]))")]
#[case(json!({"range":{"nanos":{"lt":"2026-01-02"}}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=nanos:[-9223372036854775808 TO 1767311999999999999], dvQuery=nanos:[-9223372036854775808 TO 1767311999999999999]), approximationQuery=Approximate(nanos:[-9223372036854775808 TO 1767311999999999999]))")]
#[case(json!({"term":{"date":"2026-01-02"}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=date:[1767312000000 TO 1767398399999], dvQuery=date:[1767312000000 TO 1767398399999]), approximationQuery=Approximate(date:[1767312000000 TO 1767398399999]))")]
#[case(json!({"term":{"date":0}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=date:[0 TO 0], dvQuery=date:[0 TO 0]), approximationQuery=Approximate(date:[0 TO 0]))")]
#[case(json!({"term":{"nanos":"2026-01-02"}}), "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=nanos:[1767312000000000000 TO 1767398399999999999], dvQuery=nanos:[1767312000000000000 TO 1767398399999999999]), approximationQuery=Approximate(nanos:[1767312000000000000 TO 1767398399999999999]))")]
#[case(json!({"terms":{"date":["2026-01-02","2026"]}}), "ConstantScore(ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=date:[1767312000000 TO 1767398399999], dvQuery=date:[1767312000000 TO 1767398399999]), approximationQuery=Approximate(date:[1767312000000 TO 1767398399999])) ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=date:[1767225600000 TO 1767311999999], dvQuery=date:[1767225600000 TO 1767311999999]), approximationQuery=Approximate(date:[1767225600000 TO 1767311999999])))")]
fn dates(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(shown(&body), expected);
}

#[rstest]
#[case(json!({"range":{"ip":{"gt":"10.0.0.1","lt":"10.0.0.9"}}}), "IndexOrDocValuesQuery(indexQuery=ip:[10.0.0.2 TO 10.0.0.8], dvQuery=ip:[[0 0 0 0 0 0 0 0 0 0 ff ff a 0 0 2] TO [0 0 0 0 0 0 0 0 0 0 ff ff a 0 0 8]])")]
#[case(json!({"range":{"ip":{"gte":"10.0.0.0"}}}), "IndexOrDocValuesQuery(indexQuery=ip:[10.0.0.0 TO ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff], dvQuery=ip:[[0 0 0 0 0 0 0 0 0 0 ff ff a 0 0 0] TO [ff ff ff ff ff ff ff ff ff ff ff ff ff ff ff ff]])")]
#[case(json!({"range":{"ip":{"lt":"::"}}}), r#"MatchNoDocsQuery("")"#)]
#[case(json!({"term":{"address":"2001:db8::1"}}), "address:[2001:db8:0:0:0:0:0:1 TO 2001:db8:0:0:0:0:0:1]")]
#[case(json!({"term":{"ip":"10.0.0.0/8"}}), "IndexOrDocValuesQuery(indexQuery=ip:[10.0.0.0 TO 10.255.255.255], dvQuery=ip:[[0 0 0 0 0 0 0 0 0 0 ff ff a 0 0 0] TO [0 0 0 0 0 0 0 0 0 0 ff ff a ff ff ff]])")]
#[case(json!({"term":{"ip":"10.0.0.1"}}), "IndexOrDocValuesQuery(indexQuery=ip:[10.0.0.1 TO 10.0.0.1], dvQuery=ip:[[0 0 0 0 0 0 0 0 0 0 ff ff a 0 0 1] TO [0 0 0 0 0 0 0 0 0 0 ff ff a 0 0 1]])")]
#[case(json!({"term":{"ip":"::1"}}), "IndexOrDocValuesQuery(indexQuery=ip:[0:0:0:0:0:0:0:1 TO 0:0:0:0:0:0:0:1], dvQuery=ip:[[0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1] TO [0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1]])")]
#[case(json!({"terms":{"address":["10.0.0.1","::1"]}}), "address:{0:0:0:0:0:0:0:1 10.0.0.1}")]
#[case(json!({"terms":{"ip":["10.0.0.1"]}}), "IndexOrDocValuesQuery(indexQuery=ip:[10.0.0.1 TO 10.0.0.1], dvQuery=ip:[[0 0 0 0 0 0 0 0 0 0 ff ff a 0 0 1] TO [0 0 0 0 0 0 0 0 0 0 ff ff a 0 0 1]])")]
fn addresses(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(shown(&body), expected);
}

#[rstest]
#[case(json!({"range":{"column":{"lt":5}}}), "column:[-2147483648 TO 4]")]
#[case(json!({"range":{"points":{"gte":1}}}), "ApproximateScoreQuery(originalQuery=points:[1 TO 2147483647], approximationQuery=Approximate(points:[1 TO 2147483647]))")]
#[case(json!({"range":{"word":{"gt":"a","lt":"c"}}}), "word:{a TO c}")]
#[case(json!({"term":{"column":5}}), "column:[5 TO 5]")]
#[case(json!({"term":{"points":3}}), "points:[3 TO 3]")]
#[case(json!({"term":{"word":"ab"}}), "word:[[61 62] TO [61 62]]")]
#[case(json!({"terms":{"column":[5,1]}}), "column: [1, 5]")]
#[case(json!({"terms":{"points":[5,1]}}), "points:{1 5}")]
#[case(json!({"terms":{"word":["b","a"]}}), "word:(a b)")]
fn fields_without_points_or_doc_values(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(shown(&body), expected);
}

#[rstest]
#[case(json!({"match":{"byte":{"lenient":true,"query":"x"}}}), r#"MatchNoDocsQuery("failed [byte] query, caused by number_format_exception:[For input string: "x"]")"#)]
#[case(json!({"match":{"date":{"lenient":true,"query":"x"}}}), r#"MatchNoDocsQuery("failed [date] query, caused by parse_exception:[failed to parse date field [x] with format [strict_date_optional_time||epoch_millis]: [failed to parse date field [x] with format [strict_date_optional_time||epoch_millis]]]")"#)]
#[case(json!({"match":{"double":{"lenient":true,"query":"x"}}}), r#"MatchNoDocsQuery("failed [double] query, caused by number_format_exception:[For input string: "x"]")"#)]
#[case(json!({"match":{"flag":{"lenient":true,"query":"x"}}}), r#"MatchNoDocsQuery("failed [flag] query, caused by illegal_argument_exception:[Can't parse boolean value [x], expected [true] or [false]]")"#)]
#[case(json!({"match":{"ip":{"lenient":true,"query":"x"}}}), r#"MatchNoDocsQuery("failed [ip] query, caused by illegal_argument_exception:['x' is not an IP string literal.]")"#)]
#[case(json!({"multi_match":{"fields":["long","t"],"lenient":true,"query":"x"}}), r#"(t:x | MatchNoDocsQuery("failed [long] query, caused by number_format_exception:[For input string: "x"]"))"#)]
fn values_that_a_lenient_query_does_not_read(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(shown(&body), expected);
}
