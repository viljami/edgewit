use rstest::rstest;

use super::rounded;
use crate::ppl::table::tests::check;

/// Queries and what they show, as OpenSearch 3.10 answers them (ADR 0414 has the exceptions).
const SHOWN: &[(&str, &str)] = &[
    (
        "source=events | bin n | fields id, n",
        r#"id,n [[1,"0E0-100.0"],[2,"0E0-100.0"],[3,"0E0-100.0"],[4,"0E0-100.0"],[5,"0E0-100.0"],[6,null],[7,"-100.0-0E0"],[8,"100.0-200.0"]]"#,
    ),
    (
        "source=events | bin n as m | fields id, n, m",
        r#"id,n,m [[1,10,"0E0-100.0"],[2,20,"0E0-100.0"],[3,35,"0E0-100.0"],[4,40,"0E0-100.0"],[5,55,"0E0-100.0"],[6,null,null],[7,-7,"-100.0-0E0"],[8,100,"100.0-200.0"]]"#,
    ),
    (
        "source=events | bin n span=10 | fields id, n",
        r#"id,n [[1,"10-20"],[2,"20-30"],[3,"30-40"],[4,"40-50"],[5,"50-60"],[6,null],[7,"-10-0"],[8,"100-110"]]"#,
    ),
    (
        "source=events | bin n span=7 | fields id, n",
        r#"id,n [[1,"7-14"],[2,"14-21"],[3,"35-42"],[4,"35-42"],[5,"49-56"],[6,null],[7,"-7-0"],[8,"98-105"]]"#,
    ),
    (
        "source=events | bin n span=2.5 | fields id, n",
        r#"id,n [[1,"10.0-12.5"],[2,"20.0-22.5"],[3,"35.0-37.5"],[4,"40.0-42.5"],[5,"55.0-57.5"],[6,null],[7,"-7.5--5.0"],[8,"100.0-102.5"]]"#,
    ),
    (
        "source=events | bin p span=10 | fields id, p",
        r#"id,p [[1,"0-10"],[2,"0-10"],[3,null],[4,"0-10"],[5,"-10-0"],[6,"120-130"],[7,"30-40"],[8,"0-10"]]"#,
    ),
    (
        "source=events | bin p span=2.5 | fields id, p",
        r#"id,p [[1,"0.0-2.5"],[2,"2.5-5.0"],[3,null],[4,"7.5-10.0"],[5,"-5.0--2.5"],[6,"120.0-122.5"],[7,"32.5-35.0"],[8,"0.0-2.5"]]"#,
    ),
    (
        "source=events | bin p span=0.1 | fields id, p",
        r#"id,p [[1,"1.50-1.60"],[2,"2.50-2.60"],[3,null],[4,"9.20-9.30"],[5,"-3.50--3.40"],[6,"120.00-120.10"],[7,"33.00-33.10"],[8,"0.50-0.60"]]"#,
    ),
    (
        "source=events | bin n bins=3 | fields id, n",
        r#"id,n [[1,"0-100"],[2,"0-100"],[3,"0-100"],[4,"0-100"],[5,"0-100"],[6,null],[7,"-100-0"],[8,"100-200"]]"#,
    ),
    (
        "source=events | bin n bins=10 | fields id, n",
        r#"id,n [[1,"0-100"],[2,"0-100"],[3,"0-100"],[4,"0-100"],[5,"0-100"],[6,null],[7,"-100-0"],[8,"100-200"]]"#,
    ),
    (
        "source=events | bin n bins=2 | fields id, n",
        r#"id,n [[1,"0-1000"],[2,"0-1000"],[3,"0-1000"],[4,"0-1000"],[5,"0-1000"],[6,null],[7,"-1000-0"],[8,"0-1000"]]"#,
    ),
    (
        "source=events | bin n bins=100 | fields id, n",
        r#"id,n [[1,"10-20"],[2,"20-30"],[3,"30-40"],[4,"40-50"],[5,"50-60"],[6,null],[7,"-10-0"],[8,"100-110"]]"#,
    ),
    (
        "source=events | bin p bins=5 | fields id, p",
        r#"id,p [[1,"0-100"],[2,"0-100"],[3,null],[4,"0-100"],[5,"-100-0"],[6,"100-200"],[7,"0-100"],[8,"0-100"]]"#,
    ),
    (
        "source=events | bin n minspan=5 | fields id, n",
        r#"id,n [[1,"0-100"],[2,"0-100"],[3,"0-100"],[4,"0-100"],[5,"0-100"],[6,null],[7,"-100-0"],[8,"100-200"]]"#,
    ),
    (
        "source=events | bin n minspan=15 | fields id, n",
        r#"id,n [[1,"0-100"],[2,"0-100"],[3,"0-100"],[4,"0-100"],[5,"0-100"],[6,null],[7,"-100-0"],[8,"100-200"]]"#,
    ),
    (
        "source=events | bin n minspan=150 | fields id, n",
        r#"id,n [[1,"0-1000"],[2,"0-1000"],[3,"0-1000"],[4,"0-1000"],[5,"0-1000"],[6,null],[7,"-1000-0"],[8,"0-1000"]]"#,
    ),
    (
        "source=events | bin p minspan=15 | fields id, p",
        r#"id,p [[1,"0-100"],[2,"0-100"],[3,null],[4,"0-100"],[5,"-100-0"],[6,"100-200"],[7,"0-100"],[8,"0-100"]]"#,
    ),
    (
        "source=events | bin n start=0 end=1000 | fields id, n",
        r#"id,n [[1,"0-1000"],[2,"0-1000"],[3,"0-1000"],[4,"0-1000"],[5,"0-1000"],[6,null],[7,"-1000-0"],[8,"0-1000"]]"#,
    ),
    (
        "source=events | bin n start=0 end=50 | fields id, n",
        r#"id,n [[1,"0-100"],[2,"0-100"],[3,"0-100"],[4,"0-100"],[5,"0-100"],[6,null],[7,"-100-0"],[8,"100-200"]]"#,
    ),
    (
        "source=events | bin n start=0 | fields id, n",
        "id,n [[1,null],[2,null],[3,null],[4,null],[5,null],[6,null],[7,null],[8,null]]",
    ),
    (
        "source=events | bin n end=1000 | fields id, n",
        "id,n [[1,null],[2,null],[3,null],[4,null],[5,null],[6,null],[7,null],[8,null]]",
    ),
    (
        "source=events | bin n bins=5 start=0 end=1000 | fields id, n",
        r#"id,n [[1,"0-100"],[2,"0-100"],[3,"0-100"],[4,"0-100"],[5,"0-100"],[6,null],[7,"-100-0"],[8,"100-200"]]"#,
    ),
    (
        "source=events | bin n minspan=5 start=0 end=1000 | fields id, n",
        r#"id,n [[1,"0-100"],[2,"0-100"],[3,"0-100"],[4,"0-100"],[5,"0-100"],[6,null],[7,"-100-0"],[8,"100-200"]]"#,
    ),
    (
        "source=events | bin n span=log10 | fields id, n",
        r#"id,n [[1,"10.0-100.0"],[2,"10.0-100.0"],[3,"10.0-100.0"],[4,"10.0-100.0"],[5,"10.0-100.0"],[6,"Invalid"],[7,"Invalid"],[8,"100.0-1000.0"]]"#,
    ),
    (
        "source=events | bin n span=2log10 | fields id, n",
        r#"id,n [[1,"2.0-20.0"],[2,"20.0-200.0"],[3,"20.0-200.0"],[4,"20.0-200.0"],[5,"20.0-200.0"],[6,"Invalid"],[7,"Invalid"],[8,"20.0-200.0"]]"#,
    ),
    (
        "source=events | bin n span=log2 | fields id, n",
        r#"id,n [[1,"8.0-16.0"],[2,"16.0-32.0"],[3,"32.0-64.0"],[4,"32.0-64.0"],[5,"32.0-64.0"],[6,"Invalid"],[7,"Invalid"],[8,"64.0-128.0"]]"#,
    ),
    (
        "source=events | bin n span=1.5log3 | fields id, n",
        r#"id,n [[1,"4.5-13.5"],[2,"13.5-40.5"],[3,"13.5-40.5"],[4,"13.5-40.5"],[5,"40.5-121.5"],[6,"Invalid"],[7,"Invalid"],[8,"40.5-121.5"]]"#,
    ),
    (
        "source=events | bin p span=log10 | fields id, p",
        r#"id,p [[1,"1.0-10.0"],[2,"1.0-10.0"],[3,"Invalid"],[4,"1.0-10.0"],[5,"Invalid"],[6,"100.0-1000.0"],[7,"10.0-100.0"],[8,"0.1-1.0"]]"#,
    ),
    (
        "source=events | bin @timestamp span=1h | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 10:00:00"],[2,"2024-01-01 10:00:00"],[3,"2024-01-01 10:00:00"],[4,"2024-01-01 10:00:00"],[5,"2024-01-01 10:00:00"],[6,"2024-01-01 11:00:00"],[7,"2024-01-02 10:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=1m | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 10:00:00"],[2,"2024-01-01 10:00:00"],[3,"2024-01-01 10:01:00"],[4,"2024-01-01 10:03:00"],[5,"2024-01-01 10:03:00"],[6,"2024-01-01 11:00:00"],[7,"2024-01-02 10:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=30s | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 10:00:00"],[2,"2024-01-01 10:00:30"],[3,"2024-01-01 10:01:00"],[4,"2024-01-01 10:03:00"],[5,"2024-01-01 10:03:30"],[6,"2024-01-01 11:00:00"],[7,"2024-01-02 10:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=7m | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 09:56:00"],[2,"2024-01-01 09:56:00"],[3,"2024-01-01 09:56:00"],[4,"2024-01-01 10:03:00"],[5,"2024-01-01 10:03:00"],[6,"2024-01-01 10:59:00"],[7,"2024-01-02 09:58:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=1d | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 00:00:00"],[2,"2024-01-01 00:00:00"],[3,"2024-01-01 00:00:00"],[4,"2024-01-01 00:00:00"],[5,"2024-01-01 00:00:00"],[6,"2024-01-01 00:00:00"],[7,"2024-01-02 00:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=2mon | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01"],[2,"2024-01"],[3,"2024-01"],[4,"2024-01"],[5,"2024-01"],[6,"2024-01"],[7,"2024-01"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=1M | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01"],[2,"2024-01"],[3,"2024-01"],[4,"2024-01"],[5,"2024-01"],[6,"2024-01"],[7,"2024-01"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=1w | fields id, `@timestamp`",
        r#"NumberFormatException: For input string: "1w""#,
    ),
    (
        "source=events | bin @timestamp span=1q | fields id, `@timestamp`",
        r#"NumberFormatException: For input string: "1q""#,
    ),
    (
        "source=events | bin @timestamp span=1y | fields id, `@timestamp`",
        r#"NumberFormatException: For input string: "1y""#,
    ),
    (
        "source=events | bin @timestamp span=500ms | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 10:00:00"],[2,"2024-01-01 10:00:40"],[3,"2024-01-01 10:01:10"],[4,"2024-01-01 10:03:00"],[5,"2024-01-01 10:03:59"],[6,"2024-01-01 11:00:00"],[7,"2024-01-02 10:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=5cs | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 10:00:00"],[2,"2024-01-01 10:00:40"],[3,"2024-01-01 10:01:10"],[4,"2024-01-01 10:03:00"],[5,"2024-01-01 10:03:59"],[6,"2024-01-01 11:00:00"],[7,"2024-01-02 10:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=5ds | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 10:00:00"],[2,"2024-01-01 10:00:40"],[3,"2024-01-01 10:01:10"],[4,"2024-01-01 10:03:00"],[5,"2024-01-01 10:03:59"],[6,"2024-01-01 11:00:00"],[7,"2024-01-02 10:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=5us | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 10:00:00"],[2,"2024-01-01 10:00:40"],[3,"2024-01-01 10:01:10"],[4,"2024-01-01 10:03:00"],[5,"2024-01-01 10:03:59"],[6,"2024-01-01 11:00:00"],[7,"2024-01-02 10:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=7h aligntime=earliest | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 09:00:00"],[2,"2024-01-01 09:00:00"],[3,"2024-01-01 09:00:00"],[4,"2024-01-01 09:00:00"],[5,"2024-01-01 09:00:00"],[6,"2024-01-01 09:00:00"],[7,"2024-01-02 06:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=7h aligntime=latest | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 09:00:00"],[2,"2024-01-01 09:00:00"],[3,"2024-01-01 09:00:00"],[4,"2024-01-01 09:00:00"],[5,"2024-01-01 09:00:00"],[6,"2024-01-01 09:00:00"],[7,"2024-01-02 06:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=7h aligntime=1500000000 | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 07:40:00"],[2,"2024-01-01 07:40:00"],[3,"2024-01-01 07:40:00"],[4,"2024-01-01 07:40:00"],[5,"2024-01-01 07:40:00"],[6,"2024-01-01 07:40:00"],[7,"2024-01-02 04:40:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=7h aligntime='2024-01-01 03:00:00' | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 09:00:00"],[2,"2024-01-01 09:00:00"],[3,"2024-01-01 09:00:00"],[4,"2024-01-01 09:00:00"],[5,"2024-01-01 09:00:00"],[6,"2024-01-01 09:00:00"],[7,"2024-01-02 06:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=7h aligntime='@d+3h' | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 10:00:00"],[2,"2024-01-01 10:00:00"],[3,"2024-01-01 10:00:00"],[4,"2024-01-01 10:00:00"],[5,"2024-01-01 10:00:00"],[6,"2024-01-01 10:00:00"],[7,"2024-01-02 07:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp bins=3 | fields id, `@timestamp`",
        "IllegalArgumentException: The 'bins' parameter is not supported on a timestamp field in this context.",
    ),
    (
        "source=events | bin @timestamp | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 10:00:00"],[2,"2024-01-01 10:00:00"],[3,"2024-01-01 10:00:00"],[4,"2024-01-01 10:00:00"],[5,"2024-01-01 10:00:00"],[6,"2024-01-01 11:00:00"],[7,"2024-01-02 10:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp minspan=1h | fields id, `@timestamp`",
        "IllegalArgumentException: Minspan binning is only supported for numeric fields, not time-based fields",
    ),
    (
        "source=events | bin @timestamp span=10 | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 08:00:00"],[2,"2024-01-01 08:00:00"],[3,"2024-01-01 08:00:00"],[4,"2024-01-01 08:00:00"],[5,"2024-01-01 08:00:00"],[6,"2024-01-01 08:00:00"],[7,"2024-01-02 04:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin k span=10 | fields id, k",
        "id,k [[1,null],[2,null],[3,null],[4,null],[5,null],[6,null],[7,null],[8,null]]",
    ),
    (
        "source=events | bin k | fields id, k",
        "id,k [[1,null],[2,null],[3,null],[4,null],[5,null],[6,null],[7,null],[8,null]]",
    ),
    (
        "source=events | bin b span=10 | fields id, b",
        "SemanticCheckException: Cannot apply binning to field 'b': unsupported type",
    ),
    (
        "source=events | bin n span=1h | fields id, n",
        r#"id,n [[1,"10-11"],[2,"20-21"],[3,"35-36"],[4,"40-41"],[5,"55-56"],[6,null],[7,"-7--6"],[8,"100-101"]]"#,
    ),
    (
        "source=events | bin n span=0 | fields id, n",
        "id,n [[1,null],[2,null],[3,null],[4,null],[5,null],[6,null],[7,null],[8,null]]",
    ),
    (
        "source=events | bin zz",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=events | bin o.a span=5 | fields id, o.a, o",
        r#"id,o.a,o [[1,"0-5",{"a":2}],[2,"0-5",{"a":4}],[3,"5-10",{"a":6}],[4,"5-10",{"a":8}],[5,"10-15",{"a":10}],[6,"10-15",{"a":12}],[7,"10-15",{"a":14}],[8,"15-20",{"a":16}]]"#,
    ),
    (
        "source=events | bin n span=10 bins=3 minspan=4 | fields id, n",
        r#"id,n [[1,"10-20"],[2,"20-30"],[3,"30-40"],[4,"40-50"],[5,"50-60"],[6,null],[7,"-10-0"],[8,"100-110"]]"#,
    ),
    (
        "source=events | bin n span=50 | stats count() by n",
        r#"count(),n [[1,null],[1,"-50-0"],[4,"0-50"],[1,"100-150"],[1,"50-100"]]"#,
    ),
    (
        "source=events | bin n span=100000000 | fields id, n",
        r#"id,n [[1,"0-100000000"],[2,"0-100000000"],[3,"0-100000000"],[4,"0-100000000"],[5,"0-100000000"],[6,null],[7,"-100000000-0"],[8,"0-100000000"]]"#,
    ),
    (
        "source=events | eval m = '15' | bin m span=10 | fields id, m",
        r#"id,m [[1,"10-20"],[2,"10-20"],[3,"10-20"],[4,"10-20"],[5,"10-20"],[6,"10-20"],[7,"10-20"],[8,"10-20"]]"#,
    ),
    (
        "source=events | stats count() as c by k | bin c span=2",
        r#"k,c [[null,"0-2"],["a","2-4"],["b","2-4"],["c","0-2"]]"#,
    ),
    (
        "source=events | bin n span=10 AS q | fields id, n, q",
        r#"id,n,q [[1,10,"10-20"],[2,20,"20-30"],[3,35,"30-40"],[4,40,"40-50"],[5,55,"50-60"],[6,null,null],[7,-7,"-10-0"],[8,100,"100-110"]]"#,
    ),
    (
        "source=events | bin n span=50 | chart sum(p) over n by h",
        r#"n,h,sum(p) [["-50-0","v",33.0],["0-50","u",4.0],["0-50","v",9.25],["100-150","NULL",0.5],["50-100","u",-3.5]]"#,
    ),
    (
        "source=events | bin b",
        "SemanticCheckException: Cannot apply binning to field 'b': unsupported type",
    ),
    (
        "source=events | bin o",
        "SemanticCheckException: Cannot apply binning to field 'o': unsupported type",
    ),
    (
        "source=events | bin @timestamp span=log10",
        r#"NumberFormatException: For input string: "log10""#,
    ),
    (
        "source=events | bin n span=log1",
        "IllegalArgumentException: Log base must be > 1.0, got: 1.0",
    ),
    (
        "source=events | bin n span=0log10",
        "IllegalArgumentException: Log coefficient must be > 0.0, got coefficient=0.0, base=10.0",
    ),
    (
        "source=events | bin n span=10m | fields id, n",
        r#"id,n [[1,"10-20"],[2,"20-30"],[3,"30-40"],[4,"40-50"],[5,"50-60"],[6,null],[7,"-10-0"],[8,"100-110"]]"#,
    ),
    (
        "source=events | bin @timestamp span=0h | fields id, `@timestamp`",
        "id,@timestamp [[1,null],[2,null],[3,null],[4,null],[5,null],[6,null],[7,null],[8,null]]",
    ),
    (
        "source=events | bin @timestamp span=1000ms | fields id, `@timestamp`",
        "IllegalArgumentException: Sub-second span 1000ms must be less than 1 second",
    ),
    (
        "source=events | bin @timestamp span=7m aligntime='@d-1m' | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2024-01-01 09:54:00"],[2,"2024-01-01 09:54:00"],[3,"2024-01-01 10:01:00"],[4,"2024-01-01 10:01:00"],[5,"2024-01-01 10:01:00"],[6,"2024-01-01 10:57:00"],[7,"2024-01-02 09:56:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=2d aligntime='@d+3h' | fields id, `@timestamp`",
        r#"id,@timestamp [[1,"2023-12-31 00:00:00"],[2,"2023-12-31 00:00:00"],[3,"2023-12-31 00:00:00"],[4,"2023-12-31 00:00:00"],[5,"2023-12-31 00:00:00"],[6,"2023-12-31 00:00:00"],[7,"2024-01-02 00:00:00"],[8,null]]"#,
    ),
    (
        "source=events | bin @timestamp span=7m aligntime='@d+xm' | fields id, `@timestamp`",
        r#"NumberFormatException: For input string: "x""#,
    ),
    (
        "source=events | bin n span=10 aligntime=5 | fields id, n",
        r#"id,n [[1,"10-20"],[2,"20-30"],[3,"30-40"],[4,"40-50"],[5,"50-60"],[6,null],[7,"-10-0"],[8,"100-110"]]"#,
    ),
    (
        "source=events | bin n minspan=0 | fields id, n",
        "id,n [[1,null],[2,null],[3,null],[4,null],[5,null],[6,null],[7,null],[8,null]]",
    ),
    (
        "source=events | bin n start=-50 end=100 | fields id, n",
        r#"id,n [[1,"0-100"],[2,"0-100"],[3,"0-100"],[4,"0-100"],[5,"0-100"],[6,null],[7,"-100-0"],[8,"100-200"]]"#,
    ),
    (
        "source=events | bin n start=0.5 end=10.5 | fields id, n",
        r#"id,n [[1,"0-100"],[2,"0-100"],[3,"0-100"],[4,"0-100"],[5,"0-100"],[6,null],[7,"-100-0"],[8,"100-200"]]"#,
    ),
    (
        "source=events | where id = 1 | bin n | fields id, n",
        "id,n [[1,null]]",
    ),
    (
        "source=events | where id = 1 | bin n bins=3 | fields id, n",
        "id,n [[1,null]]",
    ),
    (
        "source=events | where id > 100 | bin n | fields id, n",
        "id,n []",
    ),
    (
        "source=events | eval w = p / 1000 | bin w span=0.001 | fields id, w",
        r#"id,w [[1,"0.0010-0.0020"],[2,"0.0020-0.0030"],[3,null],[4,"0.0090-0.0100"],[5,"-0.0040--0.0030"],[6,"0.1200-0.1210"],[7,"0.0330-0.0340"],[8,"0.0000-0.0010"]]"#,
    ),
    (
        "source=events | eval w = p / 1000 | bin w | fields id, w",
        "id,w [[1,null],[2,null],[3,null],[4,null],[5,null],[6,null],[7,null],[8,null]]",
    ),
    (
        "source=events | eval w = n * 1000000 | bin w | fields id, w",
        r#"id,w [[1,"0E0-1.0E8"],[2,"0E0-1.0E8"],[3,"0E0-1.0E8"],[4,"0E0-1.0E8"],[5,"0E0-1.0E8"],[6,null],[7,"-1.0E8-0E0"],[8,"1.0E8-2.0E8"]]"#,
    ),
    (
        "source=events | bin @timestamp span=1M as z | fields id, z",
        r#"id,z [[1,"2024-01"],[2,"2024-01"],[3,"2024-01"],[4,"2024-01"],[5,"2024-01"],[6,"2024-01"],[7,"2024-01"],[8,null]]"#,
    ),
    (
        "source=events | bin n span=10 | sort n | fields n",
        r#"n [[null],["-10-0"],["10-20"],["100-110"],["20-30"],["30-40"],["40-50"],["50-60"]]"#,
    ),
    (
        "source=events | bin _id span=2 | fields id",
        "id [[1],[2],[3],[4],[5],[6],[7],[8]]",
    ),
    (
        "source=events | bin n end=10 start=0 as z | fields z",
        r#"z [["0-100"],["0-100"],["0-100"],["0-100"],["0-100"],[null],["-100-0"],["100-200"]]"#,
    ),
    (
        "source=events | bin zz span=3",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=events | stats count() by span(`@timestamp`, 1h) | bin c span=3",
        "IllegalArgumentException: Field [c] not found.",
    ),
    (
        "source=events as e | bin e.n span=50 | fields id, n | head 1",
        r#"id,n [[1,"0-50"]]"#,
    ),
    (
        "source=events as e | bin e.n span=50 as m | fields n, m | head 1",
        r#"n,m [[10,"0-50"]]"#,
    ),
    (
        "source=events | eval z = 0 | bin z span=log10 | fields z | head 1",
        r#"z [["Invalid"]]"#,
    ),
    (
        "source=events | eval w = p / 100 | bin w span=0.01 | fields w | head 1",
        r#"w [["0.010-0.020"]]"#,
    ),
    (
        "source=events | bin n span=loge | fields n | head 1",
        r#"n [["7.3890560989306495-20.085536923187664"]]"#,
    ),
    (
        "source=events | bin @timestamp span=1m aligntime='@d+30s' | fields `@timestamp` | head 1",
        r#"@timestamp [["2024-01-01 09:59:30"]]"#,
    ),
];

#[test]
fn values_are_put_into_ranges() {
    check(SHOWN);
}

/// As Java's `%.2f` writes them: a half goes away from zero, and what is just below one does not.
#[rstest]
#[case::a_half(2.675, 2, "2.68")]
#[case::below_a_half(2.674, 2, "2.67")]
#[case::a_negative_half(-0.125, 2, "-0.13")]
#[case::no_more_digits(2.5, 2, "2.50")]
#[case::as_many_digits(0.25, 2, "0.25")]
fn a_half_is_rounded_away_from_zero(
    #[case] number: f64,
    #[case] digits: usize,
    #[case] expected: &str,
) {
    assert_eq!(rounded(number, digits), expected);
}
