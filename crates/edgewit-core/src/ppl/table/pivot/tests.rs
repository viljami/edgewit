use crate::ppl::table::tests::check;

/// Queries and what they show, as OpenSearch 3.10 answers them (ADR 0414 has the exceptions).
const SHOWN: &[(&str, &str)] = &[
    (
        "source=events | chart count() by h",
        r#"h,count() [["u",4],["v",3]]"#,
    ),
    (
        "source=events | chart count() over h",
        r#"h,count() [["u",4],["v",3]]"#,
    ),
    (
        "source=events | chart sum(n) by h, k",
        r#"h,k,sum(n) [["u","NULL",55],["u","a",10],["u","b",20],["v","a",35],["v","b",-7],["v","c",40]]"#,
    ),
    (
        "source=events | chart sum(n) over h by k",
        r#"h,k,sum(n) [["u","NULL",55],["u","a",10],["u","b",20],["v","a",35],["v","b",-7],["v","c",40]]"#,
    ),
    (
        "source=events | chart sum(n) as s over h by k",
        r#"h,k,s [["u","NULL",55],["u","a",10],["u","b",20],["v","a",35],["v","b",-7],["v","c",40]]"#,
    ),
    (
        "source=events | chart limit=1 sum(n) over h by k",
        r#"h,k,sum(n) [["u","NULL",55],["u","OTHER",20],["u","a",10],["v","OTHER",33],["v","a",35]]"#,
    ),
    (
        "source=events | chart limit=top1 sum(n) over h by k",
        r#"h,k,sum(n) [["u","NULL",55],["u","OTHER",20],["u","a",10],["v","OTHER",33],["v","a",35]]"#,
    ),
    (
        "source=events | chart limit=bottom1 sum(n) over h by k",
        r#"h,k,sum(n) [["u","NULL",55],["u","OTHER",10],["u","b",20],["v","OTHER",75],["v","b",-7]]"#,
    ),
    (
        "source=events | chart limit=1 useother=false sum(n) over h by k",
        r#"h,k,sum(n) [["u","a",10],["v","a",35]]"#,
    ),
    (
        "source=events | chart limit=1 otherstr='rest' nullstr='none' sum(n) over h by k",
        r#"h,k,sum(n) [["u","a",10],["u","none",55],["u","rest",20],["v","a",35],["v","rest",33]]"#,
    ),
    (
        "source=events | chart usenull=false sum(n) over h by k",
        r#"h,k,sum(n) [["u","a",10],["u","b",20],["v","a",35],["v","b",-7],["v","c",40]]"#,
    ),
    (
        "source=events | chart limit=0 sum(n) over h by k",
        r#"h,k,sum(n) [["u",null,55],["u","a",10],["u","b",20],["v","a",35],["v","b",-7],["v","c",40]]"#,
    ),
    (
        "source=events | chart limit=1 avg(n) over h by k",
        r#"h,k,avg(n) [["u","NULL",55.0],["u","OTHER",20.0],["u","a",10.0],["v","OTHER",16.5],["v","a",35.0]]"#,
    ),
    (
        "source=events | chart limit=1 count() over h by k",
        r#"h,k,count() [["u","NULL",1],["u","OTHER",1],["u","a",2],["v","OTHER",2],["v","a",1]]"#,
    ),
    (
        "source=events | chart limit=1 max(n) over h by k",
        r#"h,k,max(n) [["u","NULL",55],["u","OTHER",20],["u","a",10],["v","OTHER",40],["v","a",35]]"#,
    ),
    (
        "source=events | chart limit=1 min(n) over h by k",
        r#"h,k,min(n) [["u","NULL",55],["u","OTHER",20],["u","a",10],["v","OTHER",-7],["v","a",35]]"#,
    ),
    (
        "source=events | chart limit=1 dc(id) over h by k",
        r#"h,k,dc(id) [["u","NULL",1],["u","OTHER",1],["u","a",2],["v","OTHER",2],["v","a",1]]"#,
    ),
    (
        "source=events | chart limit=1 stddev_samp(n) over h by k",
        r#"h,k,stddev_samp(n) [["u","NULL",null],["u","OTHER",null],["u","a",null],["v","OTHER",null],["v","a",null]]"#,
    ),
    (
        "source=events | chart count() over h by b",
        r#"h,b,count() [["u","FALSE",2],["u","TRUE",2],["v","NULL",1],["v","TRUE",2]]"#,
    ),
    (
        "source=events | chart count() over b by n",
        r#"b,n,count() [[false,"100",1],[false,"20",1],[false,"NULL",1],[true,"-7",1],[true,"10",1],[true,"35",1],[true,"55",1]]"#,
    ),
    ("source=events | chart count()", "count() [[8]]"),
    (
        "source=events | chart count() over o by h",
        r#"o,h,count() [[{"a":16},"NULL",1],[{"a":10},"u",1],[{"a":12},"u",1],[{"a":2},"u",1],[{"a":4},"u",1],[{"a":14},"v",1],[{"a":6},"v",1],[{"a":8},"v",1]]"#,
    ),
    (
        "source=events | chart count() over h by o",
        "IllegalArgumentException: Cannot chart by [o] because it is an object.",
    ),
    (
        "source=events | chart count() over zz",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=events | chart sum(n) over h by k limit=1",
        r#"h,k,sum(n) [["u","NULL",55],["u","OTHER",20],["u","a",10],["v","OTHER",33],["v","a",35]]"#,
    ),
    (
        "source=events | chart sum(n) over h by k | where k = 'a'",
        r#"h,k,sum(n) [["u","a",10],["v","a",35]]"#,
    ),
    (
        "source=events | chart usenull=true count() over k",
        r#"k,count() [["a",3],["b",3],["c",1]]"#,
    ),
    (
        "source=events | chart usenull=false count() over k",
        r#"k,count() [["a",3],["b",3],["c",1]]"#,
    ),
    (
        "source=events | chart percentile(n, 50) over h by k",
        r#"h,k,percentile(n, 50) [["u","NULL",55],["u","a",10],["u","b",20],["v","a",35],["v","b",-7],["v","c",40]]"#,
    ),
    (
        "source=events | chart limit=-1 count() over h by k",
        r#"h,k,count() [["u","NULL",1],["u","OTHER",3],["v","OTHER",3]]"#,
    ),
    (
        "source=events | chart first(n) over h by k",
        r#"h,k,first(n) [["u","NULL",55],["u","a",10],["u","b",20],["v","a",35],["v","b",-7],["v","c",40]]"#,
    ),
    (
        "source=events | chart limit=2 list(n) over h by k",
        "IllegalArgumentException: Cannot chart [list(n)] by [k]: it is a list.",
    ),
    (
        "source=events | timechart count()",
        r#"@timestamp,count() [["2024-01-01 10:00:00",2],["2024-01-01 10:01:00",1],["2024-01-01 10:03:00",2],["2024-01-01 11:00:00",1],["2024-01-02 10:00:00",1]]"#,
    ),
    (
        "source=events | timechart span=1h count()",
        r#"@timestamp,count() [["2024-01-01 10:00:00",5],["2024-01-01 11:00:00",1],["2024-01-02 10:00:00",1]]"#,
    ),
    (
        "source=events | timechart span=1h count() by h",
        r#"@timestamp,h,count() [["2024-01-01 10:00:00","u",3],["2024-01-01 10:00:00","v",2],["2024-01-01 11:00:00","u",1],["2024-01-02 10:00:00","v",1]]"#,
    ),
    (
        "source=events | timechart span=1h sum(n) by k limit=1",
        r#"@timestamp,k,sum(n) [["2024-01-01 10:00:00","NULL",55],["2024-01-01 10:00:00","OTHER",60],["2024-01-01 10:00:00","a",45],["2024-01-02 10:00:00","OTHER",-7]]"#,
    ),
    (
        "source=events | timechart span=1h limit=1 sum(n) by k",
        r#"@timestamp,k,sum(n) [["2024-01-01 10:00:00","NULL",55],["2024-01-01 10:00:00","OTHER",60],["2024-01-01 10:00:00","a",45],["2024-01-02 10:00:00","OTHER",-7]]"#,
    ),
    (
        "source=events | timechart span=1h limit=1 useother=false sum(n) by k",
        r#"@timestamp,k,sum(n) [["2024-01-01 10:00:00","a",45]]"#,
    ),
    (
        "source=events | timechart span=1d avg(n) as a by h",
        r#"@timestamp,h,a [["2024-01-01 00:00:00","u",28.333333333333332],["2024-01-01 00:00:00","v",37.5],["2024-01-02 00:00:00","v",-7.0]]"#,
    ),
    (
        "source=events | timechart span=1d avg(n) as a",
        r#"@timestamp,a [["2024-01-01 00:00:00",32.0],["2024-01-02 00:00:00",-7.0]]"#,
    ),
    (
        "source=events | timechart span=1m per_second(n)",
        r#"@timestamp,per_second(n) [["2024-01-01 10:00:00",0.5],["2024-01-01 10:01:00",0.5833333333333334],["2024-01-01 10:03:00",1.5833333333333333],["2024-01-02 10:00:00",-0.11666666666666667]]"#,
    ),
    (
        "source=events | timechart span=1m per_minute(n) by h",
        r#"@timestamp,h,per_minute(n) [["2024-01-01 10:00:00","u",30.0],["2024-01-01 10:01:00","v",35.0],["2024-01-01 10:03:00","u",55.0],["2024-01-01 10:03:00","v",40.0],["2024-01-02 10:00:00","v",-7.0]]"#,
    ),
    (
        "source=events | timechart span=1h per_hour(n)",
        r#"@timestamp,per_hour(n) [["2024-01-01 10:00:00",160.0],["2024-01-02 10:00:00",-7.0]]"#,
    ),
    (
        "source=events | timechart span=1d per_day(n)",
        r#"@timestamp,per_day(n) [["2024-01-01 00:00:00",160.0],["2024-01-02 00:00:00",-7.0]]"#,
    ),
    (
        "source=events | timechart span=10m per_hour(n) as r",
        r#"@timestamp,per_hour(n) [["2024-01-01 10:00:00",960.0],["2024-01-02 10:00:00",-42.0]]"#,
    ),
    (
        "source=events | timechart span=1mon count()",
        r#"@timestamp,count() [["2024-01-01 00:00:00",7]]"#,
    ),
    (
        "source=events | timechart span=1w count()",
        r#"@timestamp,count() [["2024-01-01 00:00:00",7]]"#,
    ),
    (
        "source=events | timechart span=1q count()",
        r#"@timestamp,count() [["2024-01-01 00:00:00",7]]"#,
    ),
    (
        "source=events | timechart span=1y count()",
        r#"@timestamp,count() [["2024-01-01 00:00:00",7]]"#,
    ),
    (
        "source=events | timechart span=30s count()",
        r#"@timestamp,count() [["2024-01-01 10:00:00",1],["2024-01-01 10:00:30",1],["2024-01-01 10:01:00",1],["2024-01-01 10:03:00",1],["2024-01-01 10:03:30",1],["2024-01-01 11:00:00",1],["2024-01-02 10:00:00",1]]"#,
    ),
    (
        "source=events | timechart span=500ms count()",
        r#"@timestamp,count() [["2024-01-01 10:00:00",1],["2024-01-01 10:00:40",1],["2024-01-01 10:01:10",1],["2024-01-01 10:03:00",1],["2024-01-01 10:03:59",1],["2024-01-01 11:00:00",1],["2024-01-02 10:00:00",1]]"#,
    ),
    (
        "source=events | timechart span=1 count()",
        r#"@timestamp,count() [["2024-01-01 10:00:00",1],["2024-01-01 10:00:40",1],["2024-01-01 10:01:10",1],["2024-01-01 10:03:00",1],["2024-01-01 10:03:59",1],["2024-01-01 11:00:00",1],["2024-01-02 10:00:00",1]]"#,
    ),
    (
        "source=events | timechart timefield=n count()",
        "ExpressionEvaluationException: A span is of numbers or times, but got [INTEGER]",
    ),
    (
        "source=events | timechart timefield=zz count()",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=events | fields id, k | timechart count()",
        "IllegalArgumentException: Field [@timestamp] not found.",
    ),
    (
        "source=events | timechart count() by zz",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=events | timechart span=1h count() by b",
        r#"@timestamp,b,count() [["2024-01-01 10:00:00","FALSE",1],["2024-01-01 10:00:00","NULL",1],["2024-01-01 10:00:00","TRUE",3],["2024-01-01 11:00:00","FALSE",1],["2024-01-02 10:00:00","TRUE",1]]"#,
    ),
    (
        "source=events | timechart span=1h limit=0 count() by k",
        r#"@timestamp,k,count() [["2024-01-01 10:00:00",null,1],["2024-01-01 10:00:00","a",2],["2024-01-01 10:00:00","b",1],["2024-01-01 10:00:00","c",1],["2024-01-01 11:00:00","a",1],["2024-01-02 10:00:00","b",1]]"#,
    ),
    (
        "source=events | timechart span=1h max(p) | head 2",
        r#"@timestamp,max(p) [["2024-01-01 10:00:00",9.25],["2024-01-01 11:00:00",120.0]]"#,
    ),
    (
        "source=events | timechart span=1h per_second(p) by k",
        r#"@timestamp,k,per_second(p) [["2024-01-01 10:00:00","NULL",-0.0009722222222222222],["2024-01-01 10:00:00","a",0.0004166666666666667],["2024-01-01 10:00:00","b",0.0006944444444444445],["2024-01-01 10:00:00","c",0.0025694444444444445],["2024-01-01 11:00:00","a",0.03333333333333333],["2024-01-02 10:00:00","b",0.009166666666666667]]"#,
    ),
    (
        "source=events | timechart span=1mon per_day(n)",
        r#"@timestamp,per_day(n) [["2024-01-01 00:00:00",4.935483870967742]]"#,
    ),
    (
        "source=events | timechart span=1h limit=1 per_second(p) by k",
        r#"@timestamp,k,per_second(p) [["2024-01-01 10:00:00","NULL",-0.0009722222222222222],["2024-01-01 10:00:00","OTHER",0.003263888888888889],["2024-01-01 10:00:00","a",0.0004166666666666667],["2024-01-01 11:00:00","a",0.03333333333333333],["2024-01-02 10:00:00","OTHER",0.009166666666666667]]"#,
    ),
    (
        "source=events | timechart per_hour(n) span=1d",
        r#"@timestamp,per_hour(n) [["2024-01-01 00:00:00",6.666666666666667],["2024-01-02 00:00:00",-0.2916666666666667]]"#,
    ),
    (
        "source=events | chart count() over `@timestamp` by h",
        r#"@timestamp,h,count() [["2024-01-01 10:00:00","u",1],["2024-01-01 10:00:40","u",1],["2024-01-01 10:01:10","v",1],["2024-01-01 10:03:00","v",1],["2024-01-01 10:03:59","u",1],["2024-01-01 11:00:00","u",1],["2024-01-02 10:00:00","v",1]]"#,
    ),
    (
        "source=events | chart count() over h by `@timestamp`",
        r#"h,@timestamp,count() [["u","2024-01-01 10:00:00",1],["u","2024-01-01 10:00:40",1],["u","2024-01-01 10:03:59",1],["u","2024-01-01 11:00:00",1],["v","2024-01-01 10:01:10",1],["v","2024-01-01 10:03:00",1],["v","2024-01-02 10:00:00",1]]"#,
    ),
    (
        "source=events | chart count() over h by p",
        r#"h,p,count() [["u","-3.5",1],["u","1.5",1],["u","120.0",1],["u","2.5",1],["v","33.0",1],["v","9.25",1],["v","NULL",1]]"#,
    ),
    (
        "source=events | chart limit=1 avg(p) over b by k",
        r#"b,k,avg(p) [[false,"OTHER",1.5],[false,"a",120.0],[true,"NULL",-3.5],[true,"OTHER",33.0],[true,"a",1.5]]"#,
    ),
    (
        "source=events | chart limit=2 sum(n) over k by k",
        r#"k,k0,sum(n) [["a","a",45],["b","b",113],["c","OTHER",40]]"#,
    ),
    (
        "source=events | chart limit=1 latest(n) over h by k",
        r#"h,k,latest(n) [["u","NULL",55],["u","OTHER",20],["u","a",10],["v","OTHER",40],["v","a",35]]"#,
    ),
    (
        "source=events | chart limit=1 max(k) over h by k",
        r#"h,k,max(k) [["u","OTHER","b"],["u","a","a"],["v","OTHER","c"],["v","a","a"]]"#,
    ),
    (
        "source=events | chart limit=1 max(`@timestamp`) over h by k",
        r#"h,k,max(`@timestamp`) [["u","NULL","2024-01-01 10:03:59"],["u","OTHER","2024-01-01 10:00:40"],["u","a","2024-01-01 11:00:00"],["v","OTHER","2024-01-02 10:00:00"],["v","a","2024-01-01 10:01:10"]]"#,
    ),
    (
        "source=events | chart limit=0 sum(n) over h by b",
        r#"h,b,sum(n) [["u",false,20],["u",true,65],["v",null,40],["v",true,28]]"#,
    ),
    (
        "source=events | chart count() over h limit=1 useother=false",
        r#"h,count() [["u",4],["v",3]]"#,
    ),
    (
        "source=events | chart count() as h over h by k",
        r#"h,k,h0 [["u","NULL",1],["u","a",2],["u","b",1],["v","a",1],["v","b",1],["v","c",1]]"#,
    ),
    (
        "source=events | chart count() over h by h",
        r#"h,h0,count() [["u","u",4],["v","v",3]]"#,
    ),
    (
        "source=events | stats count() as c, sum(n) by h | chart max(c) over h",
        r#"h,max(c) [["u",4],["v",3]]"#,
    ),
    (
        "source=events | chart count() by h limit=1",
        r#"h,count() [["u",4],["v",3]]"#,
    ),
    (
        "source=events | where id > 6 | chart count() by h k",
        r#"h,k,count() [["v","b",1]]"#,
    ),
    (
        "source=events | chart limit=1 useother=false sum(n) over id by k",
        r#"id,k,sum(n) [[2,"b",20],[7,"b",-7],[8,"b",100]]"#,
    ),
    (
        "source=events | where id < 3 | timechart span=1w per_day(n)",
        r#"@timestamp,per_day(n) [["2024-01-01 00:00:00",4.285714285714286]]"#,
    ),
    (
        "source=events | stats list(k) as l by id | chart count() over id by l",
        "IllegalArgumentException: Cannot chart by [l] because it holds multiple values.",
    ),
];

#[test]
fn groups_become_the_columns_of_a_chart() {
    check(SHOWN);
}
