use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    mapping::FieldType,
    ppl::{parser::parse, plan::plan, table::tests::check},
    sql::{
        SqlError,
        expression::{Context, Dialect},
        grouped::{Grouping, Groups},
        kind::Kind,
    },
};

/// Queries and what they show, as OpenSearch 3.10 answers them (ADR 0414 has the exceptions).
const SHOWN: &[(&str, &str)] = &[
    (
        "source=events | streamstats count() | fields id, `count()`",
        "id,count() [[1,1],[2,2],[3,3],[4,4],[5,5],[6,6],[7,7],[8,8]]",
    ),
    (
        "source=events | sort id | streamstats count() as c, sum(n) as s, avg(n) as a, min(n), max(n) | fields id, c, s, a, `min(n)`, `max(n)`",
        "id,c,s,a,min(n),max(n) [[1,1,10,10.0,10,10],[2,2,30,15.0,10,20],[3,3,65,21.666666666666668,10,35],[4,4,105,26.25,10,40],[5,5,160,32.0,10,55],[6,6,160,32.0,10,55],[7,7,153,25.5,-7,55],[8,8,253,36.142857142857146,-7,100]]",
    ),
    (
        "source=events | sort id | streamstats sum(n) as s by k | fields id, k, s",
        r#"id,k,s [[1,"a",10],[2,"b",20],[3,"a",45],[4,"c",40],[5,null,55],[6,"a",45],[7,"b",13],[8,"b",113]]"#,
    ),
    (
        "source=events | sort id | streamstats bucket_nullable=false sum(n) as s by k | fields id, k, s",
        r#"id,k,s [[1,"a",10],[2,"b",20],[3,"a",45],[4,"c",40],[5,null,null],[6,"a",45],[7,"b",13],[8,"b",113]]"#,
    ),
    (
        "source=events | sort id | streamstats current=false sum(n) as s, count() as c | fields id, s, c",
        "id,s,c [[1,null,0],[2,10,1],[3,30,2],[4,65,3],[5,105,4],[6,160,5],[7,160,6],[8,153,7]]",
    ),
    (
        "source=events | sort id | streamstats window=2 sum(n) as s | fields id, s",
        "id,s [[1,10],[2,30],[3,55],[4,75],[5,95],[6,55],[7,-7],[8,93]]",
    ),
    (
        "source=events | sort id | streamstats window=2 current=false sum(n) as s | fields id, s",
        "id,s [[1,null],[2,10],[3,30],[4,55],[5,75],[6,95],[7,55],[8,-7]]",
    ),
    (
        "source=events | sort id | streamstats window=2 sum(n) as s by h | fields id, h, s",
        r#"id,h,s [[1,"u",10],[2,"u",30],[3,"v",35],[4,"v",75],[5,"u",55],[6,"u",55],[7,"v",-7],[8,null,100]]"#,
    ),
    (
        "source=events | sort id | streamstats window=2 global=false sum(n) as s by h | fields id, h, s",
        r#"id,h,s [[1,"u",10],[2,"u",30],[3,"v",35],[4,"v",75],[5,"u",75],[6,"u",55],[7,"v",33],[8,null,100]]"#,
    ),
    (
        "source=events | sort id | streamstats window=2 global=false current=false sum(n) as s by h | fields id, h, s",
        r#"id,h,s [[1,"u",null],[2,"u",10],[3,"v",null],[4,"v",35],[5,"u",30],[6,"u",75],[7,"v",75],[8,null,null]]"#,
    ),
    (
        "source=events | sort id | streamstats window=0 sum(n) as s | fields id, s",
        "id,s [[1,10],[2,30],[3,65],[4,105],[5,160],[6,160],[7,153],[8,253]]",
    ),
    (
        r#"source=events | sort id | streamstats reset_before="(n > 35)" sum(n) as s | fields id, n, s"#,
        "SemanticCheckException: A condition must be a boolean, but got [STRING]",
    ),
    (
        "source=events | sort id | streamstats reset_before=(n > 35) sum(n) as s | fields id, n, s",
        "id,n,s [[1,10,10],[2,20,30],[3,35,65],[4,40,40],[5,55,55],[6,null,55],[7,-7,48],[8,100,100]]",
    ),
    (
        "source=events | sort id | streamstats reset_after=(n > 35) sum(n) as s | fields id, n, s",
        "id,n,s [[1,10,10],[2,20,30],[3,35,65],[4,40,105],[5,55,55],[6,null,null],[7,-7,-7],[8,100,93]]",
    ),
    (
        "source=events | sort id | streamstats reset_after=(n > 35) reset_before=n=20 sum(n) as s by h | fields id, h, n, s",
        r#"id,h,n,s [[1,"u",10,10],[2,"u",20,20],[3,"v",35,35],[4,"v",40,75],[5,"u",55,55],[6,"u",null,null],[7,"v",-7,-7],[8,null,100,100]]"#,
    ),
    (
        "source=events | sort id | streamstats window=2 reset_after=(n > 35) sum(n) as s by h | fields id, h, n, s",
        r#"id,h,n,s [[1,"u",10,10],[2,"u",20,30],[3,"v",35,35],[4,"v",40,75],[5,"u",55,55],[6,"u",null,null],[7,"v",-7,-7],[8,null,100,100]]"#,
    ),
    (
        "source=events | sort id | streamstats distinct_count(k) as d, dc(h) | fields id, d, `dc(h)`",
        "id,d,dc(h) [[1,1,1],[2,2,1],[3,2,2],[4,3,2],[5,3,2],[6,3,2],[7,3,2],[8,3,2]]",
    ),
    (
        "source=events | sort id | streamstats stddev_samp(n), var_pop(n) | fields id, `stddev_samp(n)`, `var_pop(n)`",
        "id,stddev_samp(n),var_pop(n) [[1,null,0.0],[2,7.0710678118654755,25.0],[3,12.583057392117917,105.55555555555559],[4,13.768926368215256,142.1875],[5,17.53567791675018,246.0],[6,17.53567791675018,246.0],[7,22.34949663862701,416.25],[8,34.77273151684891,1036.4081632653063]]",
    ),
    (
        "source=events | sort id | streamstats first(k), last(k) | fields id, `first(k)`, `last(k)`",
        "CalciteUnsupportedException: Unexpected window function: first",
    ),
    (
        "source=events | sort id | streamstats earliest(k), latest(k) | fields id, `earliest(k)`, `latest(k)`",
        r#"id,earliest(k),latest(k) [[1,"a","a"],[2,"a","b"],[3,"a","a"],[4,"a","c"],[5,"a","c"],[6,"a","a"],[7,"a","b"],[8,"a","b"]]"#,
    ),
    (
        "source=events | sort id | streamstats list(k) | fields id, `list(k)`",
        "CalciteUnsupportedException: Unexpected window function: list",
    ),
    (
        "source=events | sort id | streamstats percentile(n, 50) | fields id",
        "CalciteUnsupportedException: Unexpected window function: percentile",
    ),
    (
        "source=events | sort id | streamstats sum(n) as s by span(n, 50) as g | fields id, n, s",
        "id,n,s [[1,10,10],[2,20,30],[3,35,65],[4,40,105],[5,55,55],[6,null,null],[7,-7,-7],[8,100,100]]",
    ),
    (
        "source=events | sort id | streamstats sum(n) as n | fields id, n, n0",
        "id,n,n0 [[1,10,10],[2,20,30],[3,35,65],[4,40,105],[5,55,160],[6,null,160],[7,-7,153],[8,100,253]]",
    ),
    (
        "source=events | sort id | streamstats window=3 current=false global=true sum(n) as s, count(k) as c by k | fields id, k, s, c",
        r#"id,k,s,c [[1,"a",null,0],[2,"b",null,0],[3,"a",10,1],[4,"c",null,0],[5,null,null,0],[6,"a",35,1],[7,"b",null,0],[8,"b",-7,1]]"#,
    ),
    (
        "source=events | sort id | streamstats row_number() as r | fields id, r",
        "id,r [[1,1],[2,2],[3,3],[4,4],[5,5],[6,6],[7,7],[8,8]]",
    ),
    (
        "source=events | streamstats sum(zz)",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=events | sort id | streamstats min(k), max(@timestamp) | fields id, `min(k)`, `max(@timestamp)`",
        r#"id,min(k),max(@timestamp) [[1,"a","2024-01-01 10:00:00"],[2,"a","2024-01-01 10:00:40"],[3,"a","2024-01-01 10:01:10"],[4,"a","2024-01-01 10:03:00"],[5,"a","2024-01-01 10:03:59"],[6,"a","2024-01-01 11:00:00"],[7,"a","2024-01-02 10:00:00"],[8,"a","2024-01-02 10:00:00"]]"#,
    ),
    (
        "source=events | sort id | streamstats count(b) as c, count(n) by b | fields id, b, c, `count(n)`",
        "id,b,c,count(n) [[1,true,1,1],[2,false,1,1],[3,true,2,2],[4,null,0,1],[5,true,3,3],[6,false,2,1],[7,true,4,4],[8,false,3,2]]",
    ),
    (
        "source=events | sort id | head 4 | streamstats count() as c | where c > 2 | fields id, c",
        "id,c [[3,3],[4,4]]",
    ),
    (
        "source=events | sort id | streamstats window=2 sum(n) as s, count() as c by h | fields id, h, s, c",
        r#"id,h,s,c [[1,"u",10,1],[2,"u",30,2],[3,"v",35,1],[4,"v",75,2],[5,"u",55,1],[6,"u",55,2],[7,"v",-7,1],[8,null,100,1]]"#,
    ),
    (
        "source=events | sort id | streamstats window=3 bucket_nullable=false sum(n) as s by k | fields id, k, s",
        r#"id,k,s [[1,"a",10],[2,"b",20],[3,"a",45],[4,"c",40],[5,null,55],[6,"a",null],[7,"b",-7],[8,"b",93]]"#,
    ),
    (
        "source=events | sort id | streamstats window=3 sum(n) as s by k | fields id, k, s",
        r#"id,k,s [[1,"a",10],[2,"b",20],[3,"a",45],[4,"c",40],[5,null,55],[6,"a",null],[7,"b",-7],[8,"b",93]]"#,
    ),
    (
        "source=events | sort id | streamstats window=2 reset_before=n=40 sum(n) as s | fields id, s",
        "id,s [[1,10],[2,30],[3,55],[4,40],[5,95],[6,55],[7,-7],[8,93]]",
    ),
    (
        "source=events | sort id | streamstats window=2 current=false reset_before=n=40 sum(n) as s | fields id, s",
        "id,s [[1,null],[2,10],[3,30],[4,null],[5,40],[6,95],[7,55],[8,-7]]",
    ),
    (
        "source=events | sort id | streamstats current=false reset_after=n=40 count() as s | fields id, s",
        "id,s [[1,0],[2,1],[3,2],[4,3],[5,0],[6,1],[7,2],[8,3]]",
    ),
    (
        "source=events | sort id | streamstats window=2 global=false reset_after=n=40 count() as s by h | fields id, h, s",
        r#"id,h,s [[1,"u",1],[2,"u",2],[3,"v",1],[4,"v",2],[5,"u",1],[6,"u",2],[7,"v",1],[8,null,1]]"#,
    ),
    (
        "source=events | sort id | streamstats window=3 reset_after=n=40 count() as s by k | fields id, k, s",
        r#"id,k,s [[1,"a",1],[2,"b",1],[3,"a",2],[4,"c",1],[5,null,1],[6,"a",1],[7,"b",1],[8,"b",2]]"#,
    ),
    (
        "source=events | sort id | streamstats bucket_nullable=false reset_after=n=40 count() as s by k | fields id, k, s",
        r#"id,k,s [[1,"a",1],[2,"b",1],[3,"a",2],[4,"c",1],[5,null,0],[6,"a",1],[7,"b",1],[8,"b",2]]"#,
    ),
    (
        "source=events | sort id | streamstats reset_before=n count() as s | fields id, s",
        "SemanticCheckException: A condition must be a boolean, but got [INTEGER]",
    ),
    (
        "source=events | sort id | streamstats reset_before=zz=1 count() as s | fields id, s",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=events | sort id | streamstats window=2 reset_after=n=1 row_number() as s by h | fields id, h, s",
        r#"id,h,s [[1,"u",1],[2,"u",2],[3,"v",1],[4,"v",2],[5,"u",1],[6,"u",2],[7,"v",1],[8,null,1]]"#,
    ),
    (
        "source=events | sort id | eventstats earliest(k), latest(n), row_number() by h | fields id, h, `earliest(k)`, `latest(n)`, `row_number()`",
        r#"id,h,earliest(k),latest(n),row_number() [[1,"u","a",55,1],[2,"u","a",55,1],[3,"v","a",-7,1],[4,"v","a",-7,1],[5,"u","a",55,1],[6,"u","a",55,1],[7,"v","a",-7,1],[8,null,null,null,1]]"#,
    ),
    (
        "source=events | fields id, k | streamstats latest(k)",
        "IllegalArgumentException: Default @timestamp field not found. Please specify a time field explicitly.",
    ),
    (
        "source=events | stats earliest(k), latest(k) by h",
        r#"earliest(k),latest(k),h [[null,null,null],["a","a","u"],["a","b","v"]]"#,
    ),
    (
        "source=events | sort id | streamstats window=2 current=true global=true bucket_nullable=true count() | fields id, `count()`",
        "id,count() [[1,1],[2,2],[3,2],[4,2],[5,2],[6,2],[7,2],[8,2]]",
    ),
    (
        "source=events | sort id | streamstats global=true window=2 current=true count() | fields id, `count()`",
        "id,count() [[1,1],[2,2],[3,2],[4,2],[5,2],[6,2],[7,2],[8,2]]",
    ),
    (
        "source=events | sort id | streamstats window=2 window=3 count() | fields id, `count()`",
        "id,count() [[1,1],[2,2],[3,2],[4,2],[5,2],[6,2],[7,2],[8,2]]",
    ),
    (
        "source=events | stats count() as c by k | streamstats sum(c) as t",
        r#"c,k,t [[1,null,1],[3,"a",4],[3,"b",7],[1,"c",8]]"#,
    ),
    (
        "source=events | sort id | streamstats sum(p) as s | fields id, s",
        "id,s [[1,1.5],[2,4.0],[3,4.0],[4,13.25],[5,9.75],[6,129.75],[7,162.75],[8,163.25]]",
    ),
    (
        "source=events | sort id | streamstats sum(n + 1) as s | fields id, s",
        "id,s [[1,11],[2,32],[3,68],[4,109],[5,165],[6,165],[7,159],[8,260]]",
    ),
    (
        "source=events | sort id | streamstats sum(o.a) as s by o.a | fields id, s",
        "id,s [[1,2],[2,4],[3,6],[4,8],[5,10],[6,12],[7,14],[8,16]]",
    ),
    (
        "source=events | sort id | fields id, h, k, n | streamstats window=2 sum(n) as s, count() as c by h",
        r#"id,h,k,n,s,c [[1,"u","a",10,10,1],[2,"u","b",20,30,2],[3,"v","a",35,35,1],[4,"v","c",40,75,2],[5,"u",null,55,55,1],[6,"u","a",null,55,2],[7,"v","b",-7,-7,1],[8,null,"b",100,100,1]]"#,
    ),
    (
        "source=events | sort id | fields id, h, k, n | streamstats window=3 current=false sum(n) as s, count(k) as c by h",
        r#"id,h,k,n,s,c [[1,"u","a",10,null,0],[2,"u","b",20,10,1],[3,"v","a",35,null,0],[4,"v","c",40,35,1],[5,"u",null,55,20,1],[6,"u","a",null,55,0],[7,"v","b",-7,40,1],[8,null,"b",100,null,0]]"#,
    ),
    (
        "source=events | sort id | fields id, h, k, n | streamstats window=3 bucket_nullable=false count() as s by k",
        r#"id,h,k,n,s [[1,"u","a",10,1],[2,"u","b",20,1],[3,"v","a",35,2],[4,"v","c",40,1],[5,"u",null,55,1],[6,"u","a",null,1],[7,"v","b",-7,1],[8,null,"b",100,2]]"#,
    ),
    (
        "source=events | sort id | fields id, h, k, n | streamstats window=3 count() as s by k",
        r#"id,h,k,n,s [[1,"u","a",10,1],[2,"u","b",20,1],[3,"v","a",35,2],[4,"v","c",40,1],[5,"u",null,55,1],[6,"u","a",null,1],[7,"v","b",-7,1],[8,null,"b",100,2]]"#,
    ),
    (
        "source=events | sort id | fields id, h, k, n | streamstats window=9 current=false distinct_count(k) as s by h",
        r#"id,h,k,n,s [[1,"u","a",10,0],[2,"u","b",20,1],[3,"v","a",35,0],[4,"v","c",40,1],[5,"u",null,55,2],[6,"u","a",null,2],[7,"v","b",-7,2],[8,null,"b",100,0]]"#,
    ),
    (
        "source=events | sort id | fields id, h, k, n | streamstats window=9 row_number() as s by h",
        r#"id,h,k,n,s [[1,"u","a",10,1],[2,"u","b",20,2],[3,"v","a",35,1],[4,"v","c",40,2],[5,"u",null,55,3],[6,"u","a",null,4],[7,"v","b",-7,3],[8,null,"b",100,1]]"#,
    ),
    (
        "source=events | stats latest(n) by h",
        r#"latest(n),h [[null,null],[55,"u"],[-7,"v"]]"#,
    ),
    (
        "source=events | stats latest(n), earliest(p)",
        "latest(n),earliest(p) [[-7,1.5]]",
    ),
    (
        "source=events | stats latest(k, zz)",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=events | fields id, k | stats latest(k)",
        "IllegalArgumentException: Default @timestamp field not found. Please specify a time field explicitly.",
    ),
    (
        "source=events | sort id | eventstats latest(k, id) as a, earliest(n, k) as b | fields id, a, b",
        r#"id,a,b [[1,"b",true],[2,"b",false],[3,"b",true],[4,"b",null],[5,"b",true],[6,"b",false],[7,"b",true],[8,"b",false]]"#,
    ),
];

#[test]
fn rows_are_counted_with_those_before_them() {
    check(SHOWN);
}

/// What `stats latest(v, at)` is of `rows` of an index, each a time and a value.
fn latest(rows: &[(Value, Value)]) -> Result<Vec<Vec<Value>>, SqlError> {
    let query = parse("source=a | eval at = t | stats latest(v, at)")?;
    let select = plan(&query)?.select;
    let kinds = |name: &str| {
        Ok(match name {
            "t" => Kind::TIMESTAMP,
            _ => FieldType::Long.into(),
        })
    };
    let grouping = Grouping::new(&select, &[], Dialect::Ppl, &kinds)?;
    let context = Context::new(Dialect::Ppl);
    let mut groups = Groups::default();
    for (time, value) in rows {
        let read = |name: &str| if name == "t" { time } else { value }.clone();
        grouping.add(&mut groups, &context, &read)?;
    }
    grouping.rows(groups, &context)
}

/// Of the documents of an index, one without a time counts only where all others have none, and a missing value is a value.
#[rstest]
#[case::by_time(json!([["2024-01-02", 1], ["2024-01-01", 2]]), json!(1))]
#[case::a_time_after_none(json!([[null, 1], ["2024-01-01", 2]]), json!(2))]
#[case::none_after_a_time(json!([["2024-01-01", 1], [null, 2]]), json!(1))]
#[case::no_time(json!([[null, 1], [null, 2]]), json!(1))]
#[case::a_missing_value(json!([["2024-01-01", 1], ["2024-01-02", null]]), Value::Null)]
fn the_latest_of_an_index_goes_by_time(#[case] rows: Value, #[case] expected: Value) {
    let rows: Vec<(Value, Value)> = serde_json::from_value(rows).unwrap_or_default();

    assert_eq!(latest(&rows), Ok(vec![vec![expected]]));
}
