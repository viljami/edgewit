use super::{super::Table, Instant, numbered};
use crate::ppl::{
    parser::parse,
    table::tests::{self, check},
};

/// Queries and what OpenSearch 3.10 answers.
const CASES: &[(&str, &str)] = &[
    (
        "source=tw | where @timestamp >= '2024-07-01' and @timestamp <= '2024-07-03 23:59:59' | timechart span=6h sum(n) | timewrap 1d",
        r#"@timestamp,sum(n)_2days_before,sum(n)_1day_before,sum(n)_latest_day [["2024-07-03 00:00:00",1,null,6],["2024-07-03 06:00:00",2,4,null],["2024-07-03 12:00:00",3,null,7],["2024-07-03 18:00:00",null,null,5]]"#,
    ),
    (
        "source=tw | where @timestamp >= '2024-07-01 00:00:00' and @timestamp <= '2024-07-02 12:00:00' | timechart span=6h sum(n) | timewrap 1day",
        r#"@timestamp,sum(n)_1day_before,sum(n)_latest_day [["2024-07-02 00:00:00",1,null],["2024-07-02 06:00:00",2,4],["2024-07-02 12:00:00",null,3]]"#,
    ),
    (
        "source=tw | where @timestamp >= '2024-07-01 00:00:00' and @timestamp < '2024-07-04 00:00:00' | timechart span=6h sum(n) | timewrap 1d",
        r#"@timestamp,sum(n)_2days_before,sum(n)_1day_before,sum(n)_latest_day [["2024-07-03 00:00:00",1,null,6],["2024-07-03 06:00:00",2,4,null],["2024-07-03 12:00:00",3,null,7],["2024-07-03 18:00:00",null,null,5]]"#,
    ),
    (
        "source=tw | where @timestamp >= '2024-07-01 00:00:00' and @timestamp < '2024-07-03 00:00:00' | timechart span=6h sum(n) | timewrap 1d series=short",
        r#"@timestamp,sum(n)_s1,sum(n)_s0 [["2024-07-02 00:00:00",1,null],["2024-07-02 06:00:00",2,4],["2024-07-02 12:00:00",3,null],["2024-07-02 18:00:00",null,5]]"#,
    ),
    (
        r#"source=tw | where @timestamp >= '2024-07-01 00:00:00' and @timestamp < '2024-07-03 00:00:00' | timechart span=6h sum(n) | timewrap 1d series=exact time_format="%Y-%m-%d""#,
        r#"@timestamp,sum(n)_s1,sum(n)_s0 [["2024-07-02 00:00:00",1,null],["2024-07-02 06:00:00",2,4],["2024-07-02 12:00:00",3,null],["2024-07-02 18:00:00",null,5]]"#,
    ),
    (
        "source=tw | where @timestamp >= '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) | timewrap 2d",
        r#"@timestamp,sum(n)_2days_before,sum(n)_latest_day [["2024-07-02 06:00:00",null,4],["2024-07-02 18:00:00",null,5],["2024-07-03 00:00:00",1,6],["2024-07-03 06:00:00",2,null],["2024-07-03 12:00:00",3,7]]"#,
    ),
    (
        "source=tw | where @timestamp >= '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) | timewrap 2d series=short",
        r#"@timestamp,sum(n)_s2,sum(n)_s0 [["2024-07-02 06:00:00",null,4],["2024-07-02 18:00:00",null,5],["2024-07-03 00:00:00",1,6],["2024-07-03 06:00:00",2,null],["2024-07-03 12:00:00",3,7]]"#,
    ),
    (
        "source=tw | where @timestamp < '2024-07-05 00:00:00' and @timestamp > '2024-07-01 00:00:00' | timechart span=6h sum(n) by h | timewrap 1d",
        r#"@timestamp,h_3days_before,sum(n)_3days_before,h_2days_before,sum(n)_2days_before,h_1day_before,sum(n)_1day_before [["2024-07-03 00:00:00",null,null,null,null,"b",6],["2024-07-03 06:00:00","b",2,"b",4,null,null],["2024-07-03 12:00:00","a",3,null,null,"a",7],["2024-07-03 18:00:00",null,null,null,null,"a",5]]"#,
    ),
    (
        "source=tw | where @timestamp < '2024-07-05 00:00:00' and @timestamp > '2024-07-01 00:00:00' | timechart span=6h count() | timewrap 1d",
        r#"@timestamp,count()_3days_before,count()_2days_before,count()_1day_before [["2024-07-03 00:00:00",null,null,1],["2024-07-03 06:00:00",1,1,null],["2024-07-03 12:00:00",1,null,1],["2024-07-03 18:00:00",null,null,1]]"#,
    ),
    (
        "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 1mon",
        r#"@timestamp,sum(n)_18months_before,sum(n)_12months_before,sum(n)_5months_before,sum(n)_1month_before,sum(n)_latest_month [["2024-07-01 00:00:00",null,null,null,null,6],["2024-07-02 00:00:00",null,10,null,null,9],["2024-07-03 00:00:00",null,null,null,null,13],["2024-07-15 00:00:00",null,null,null,8,null],["2024-07-29 00:00:00",null,null,9,null,null],["2024-07-31 00:00:00",11,null,null,null,null]]"#,
    ),
    (
        "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 1month",
        r#"@timestamp,sum(n)_18months_before,sum(n)_12months_before,sum(n)_5months_before,sum(n)_1month_before,sum(n)_latest_month [["2024-07-01 00:00:00",null,null,null,null,6],["2024-07-02 00:00:00",null,10,null,null,9],["2024-07-03 00:00:00",null,null,null,null,13],["2024-07-15 00:00:00",null,null,null,8,null],["2024-07-29 00:00:00",null,null,9,null,null],["2024-07-31 00:00:00",11,null,null,null,null]]"#,
    ),
    (
        "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 1M",
        r#"@timestamp,sum(n)_18months_before,sum(n)_12months_before,sum(n)_5months_before,sum(n)_1month_before,sum(n)_latest_month [["2024-07-01 00:00:00",null,null,null,null,6],["2024-07-02 00:00:00",null,10,null,null,9],["2024-07-03 00:00:00",null,null,null,null,13],["2024-07-15 00:00:00",null,null,null,8,null],["2024-07-29 00:00:00",null,null,9,null,null],["2024-07-31 00:00:00",11,null,null,null,null]]"#,
    ),
    (
        "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 1q",
        r#"@timestamp,sum(n)_6quarters_before,sum(n)_4quarters_before,sum(n)_2quarters_before,sum(n)_1quarter_before,sum(n)_latest_quarter [["2024-07-01 00:00:00",null,null,null,null,6],["2024-07-02 00:00:00",null,10,null,null,9],["2024-07-03 00:00:00",null,null,null,null,13],["2024-07-31 00:00:00",11,null,null,null,null],["2024-08-29 00:00:00",null,null,9,null,null],["2024-09-14 00:00:00",null,null,null,8,null]]"#,
    ),
    (
        "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 1y",
        r#"@timestamp,sum(n)_1year_before,sum(n)_latest_year [["2024-01-31 00:00:00",11,null],["2024-02-29 00:00:00",null,9],["2024-06-15 00:00:00",null,8],["2024-07-01 00:00:00",10,6],["2024-07-02 00:00:00",null,9],["2024-07-03 00:00:00",null,13]]"#,
    ),
    (
        "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 1year",
        r#"@timestamp,sum(n)_1year_before,sum(n)_latest_year [["2024-01-31 00:00:00",11,null],["2024-02-29 00:00:00",null,9],["2024-06-15 00:00:00",null,8],["2024-07-01 00:00:00",10,6],["2024-07-02 00:00:00",null,9],["2024-07-03 00:00:00",null,13]]"#,
    ),
    (
        "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 2y",
        r#"@timestamp,sum(n)_2years_before,sum(n)_latest_year [["2024-01-31 00:00:00",11,null],["2024-02-29 00:00:00",null,9],["2024-06-15 00:00:00",null,8],["2024-07-01 00:00:00",10,6],["2024-07-02 00:00:00",null,9],["2024-07-03 00:00:00",null,13]]"#,
    ),
    (
        "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1d sum(n) | timewrap 6mon",
        r#"@timestamp,sum(n)_18months_before,sum(n)_12months_before,sum(n)_6months_before,sum(n)_latest_month [["2024-07-01 00:00:00",null,null,null,6],["2024-07-02 00:00:00",null,10,null,9],["2024-07-03 00:00:00",null,null,null,13],["2024-07-15 00:00:00",null,null,null,8],["2024-07-29 00:00:00",null,null,9,null],["2024-07-31 00:00:00",11,null,null,null]]"#,
    ),
    (
        "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1month sum(n) | timewrap 1y",
        r#"@timestamp,sum(n)_1year_before,sum(n)_latest_year [["2024-01-01 00:00:00",11,null],["2024-02-01 00:00:00",null,9],["2024-06-01 00:00:00",null,8],["2024-06-30 00:00:00",10,null],["2024-07-01 00:00:00",null,28]]"#,
    ),
    (
        "source=tw | where @timestamp < '2024-07-05 00:00:00' | timechart span=1h sum(n) | timewrap 1w",
        r#"@timestamp,sum(n)_74weeks_before,sum(n)_52weeks_before,sum(n)_17weeks_before,sum(n)_2weeks_before,sum(n)_latest_week [["2024-06-27 12:00:00",null,null,9,null,null],["2024-06-29 06:00:00",null,null,null,8,null],["2024-06-30 06:00:00",null,10,null,null,null],["2024-07-01 00:00:00",null,null,null,null,1],["2024-07-01 06:00:00",null,null,null,null,2],["2024-07-01 12:00:00",null,null,null,null,3],["2024-07-02 06:00:00",null,null,null,null,4],["2024-07-02 18:00:00",null,null,null,null,5],["2024-07-02 23:00:00",11,null,null,null,null],["2024-07-03 00:00:00",null,null,null,null,6],["2024-07-03 12:00:00",null,null,null,null,7]]"#,
    ),
    (
        "source=tw | where '2024-07-05 00:00:00' > @timestamp and @timestamp > '2024-07-01 00:00:00' | timechart span=6h sum(n) | timewrap 1d",
        r#"@timestamp,sum(n)_3days_before,sum(n)_2days_before,sum(n)_1day_before [["2024-07-03 00:00:00",null,null,6],["2024-07-03 06:00:00",2,4,null],["2024-07-03 12:00:00",3,null,7],["2024-07-03 18:00:00",null,null,5]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' | where @timestamp < '2024-07-05 00:00:00' | where @timestamp < '2024-07-06 00:00:00' | timechart span=6h sum(n) | timewrap 1d",
        r#"@timestamp,sum(n)_3days_before,sum(n)_2days_before,sum(n)_1day_before [["2024-07-03 00:00:00",null,null,6],["2024-07-03 06:00:00",2,4,null],["2024-07-03 12:00:00",3,null,7],["2024-07-03 18:00:00",null,null,5]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and (@timestamp < '2024-07-04 00:00:00' or n = 1) | timechart span=6h sum(n) | timewrap 1000y",
        r#"@timestamp,sum(n)_latest_year [["2024-07-01 06:00:00",2],["2024-07-01 12:00:00",3],["2024-07-02 06:00:00",4],["2024-07-02 18:00:00",5],["2024-07-03 00:00:00",6],["2024-07-03 12:00:00",7]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01T00:00:00Z' and @timestamp < '2024-07-05T00:00:00Z' | timechart span=6h sum(n) | timewrap 1d",
        r#"@timestamp,sum(n)_3days_before,sum(n)_2days_before,sum(n)_1day_before [["2024-07-03 00:00:00",null,null,6],["2024-07-03 06:00:00",2,4,null],["2024-07-03 12:00:00",3,null,7],["2024-07-03 18:00:00",null,null,5]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) | timewrap 1d | fields @timestamp",
        r#"@timestamp [["2024-07-03 00:00:00"],["2024-07-03 06:00:00"],["2024-07-03 06:00:00"],["2024-07-03 12:00:00"],["2024-07-03 12:00:00"],["2024-07-03 18:00:00"]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) | timewrap 1d | head 2",
        r#"@timestamp,sum(n)_2days_before,sum(n)_1day_before [["2024-07-03 00:00:00",null,6],["2024-07-03 06:00:00",4,null]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1d | eval x = 1",
        r#"@timestamp,s_3days_before,x_3days_before,s_2days_before,x_2days_before,s_1day_before,x_1day_before [["2024-07-03 00:00:00",null,null,null,null,6,1],["2024-07-03 06:00:00",2,1,4,1,null,null],["2024-07-03 12:00:00",3,1,null,null,7,1],["2024-07-03 18:00:00",null,null,null,null,5,1]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1d | sort - @timestamp",
        r#"@timestamp,s_3days_before,s_2days_before,s_1day_before [["2024-07-03 18:00:00",null,null,5],["2024-07-03 12:00:00",3,null,7],["2024-07-03 06:00:00",2,4,null],["2024-07-03 00:00:00",null,null,6]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | sort @timestamp | fields @timestamp, n | timewrap 1d",
        r#"@timestamp,n_3days_before,n_2days_before,n_1day_before [["2024-07-03 00:00:05",null,null,6],["2024-07-03 06:10:00",2,null,null],["2024-07-03 06:20:00",null,4,null],["2024-07-03 12:30:00",3,null,null],["2024-07-03 12:45:00",null,null,7],["2024-07-03 18:00:00",null,null,5]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | stats sum(n) as s by span(@timestamp, 6h) as t | fields t, s | timewrap 1d",
        r#"t,s_3days_before,s_2days_before,s_1day_before [["2024-07-03 00:00:00",null,null,6],["2024-07-03 06:00:00",2,4,null],["2024-07-03 12:00:00",3,null,7],["2024-07-03 18:00:00",null,null,5]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1",
        "SemanticCheckException: Invalid timewrap span unit: ",
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1ms",
        "SemanticCheckException: Unsupported time unit in timewrap: ms",
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1d SERIES=SHORT align=end",
        r#"@timestamp,s_s3,s_s2,s_s1 [["2024-07-03 00:00:00",null,null,6],["2024-07-03 06:00:00",2,4,null],["2024-07-03 12:00:00",3,null,7],["2024-07-03 18:00:00",null,null,5]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1d series=short series=relative",
        r#"@timestamp,s_3days_before,s_2days_before,s_1day_before [["2024-07-03 00:00:00",null,null,6],["2024-07-03 06:00:00",2,4,null],["2024-07-03 12:00:00",3,null,7],["2024-07-03 18:00:00",null,null,5]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1000y align=now",
        r#"@timestamp,s_latest_year [["2024-07-01 06:00:00",2],["2024-07-01 12:00:00",3],["2024-07-02 06:00:00",4],["2024-07-02 18:00:00",5],["2024-07-03 00:00:00",6],["2024-07-03 12:00:00",7]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-03 00:00:00' | timechart span=6h sum(n) as s | timewrap 1h",
        r#"@timestamp,s_42hours_before,s_36hours_before,s_18hours_before,s_6hours_before [["2024-07-02 18:00:00",2,3,4,5]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-03 00:00:00' | timechart span=10m sum(n) as s | timewrap 720m",
        r#"@timestamp,s_1440minutes_before,s_latest_minute [["2024-07-02 12:30:00",3,null],["2024-07-02 18:00:00",null,5],["2024-07-02 18:10:00",2,null],["2024-07-02 18:20:00",null,4]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-02 00:00:00' | timechart span=6h sum(n) as s | timewrap 21600s",
        r#"@timestamp,s_64800seconds_before,s_43200seconds_before [["2024-07-01 12:00:00",2,3]]"#,
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05' | timechart span=6h sum(n) as s | timewrap 100000d",
        r#"@timestamp,s_latest_day [["2024-07-01 06:00:00",2],["2024-07-01 12:00:00",3],["2024-07-02 06:00:00",4],["2024-07-02 18:00:00",5],["2024-07-03 00:00:00",6],["2024-07-03 12:00:00",7]]"#,
    ),
    (
        r#"source=tw | where @timestamp < "2024-02-10 00:00:00" | timechart span=1d count() | timewrap 1w"#,
        r#"@timestamp,count()_52weeks_before,count()_31weeks_before [["2023-07-02 00:00:00",null,1],["2023-07-04 00:00:00",1,null]]"#,
    ),
    (
        r#"source=tw | where "2024-02-10 00:00:00" > @timestamp | timechart span=1d count() | timewrap 1w"#,
        r#"@timestamp,count()_52weeks_before,count()_31weeks_before [["2023-07-02 00:00:00",null,1],["2023-07-04 00:00:00",1,null]]"#,
    ),
];

/// Where Edgewit answers otherwise (ADR 0416).
const OWN: &[(&str, &str)] = &[
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | sort @timestamp | fields n, h | timewrap 1d",
        "IllegalArgumentException: timewrap needs a time in the first column, but [n] is of type INTEGER",
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | sort @timestamp | fields h, n | timewrap 1d",
        "IllegalArgumentException: timewrap needs a time in the first column, but [h] is of type STRING",
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 0d",
        "IllegalArgumentException: The span of timewrap must be longer than 0",
    ),
    (
        "source=tw | where @timestamp > '2030-07-01 00:00:00' and @timestamp < '2030-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1d",
        "@timestamp,s []",
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-02 00:00:00' | timechart span=6h sum(n) as s | timewrap 1d | timewrap 1d",
        r#"@timestamp,s_latest_day [["2024-07-01 06:00:00",2],["2024-07-01 12:00:00",3]]"#,
    ),
    (
        "source=tw | timewrap 1d",
        "IllegalArgumentException: timewrap needs a time in the first column, but [h] is of type STRING",
    ),
    (
        "source=tw | where n = 100 | timechart span=6h sum(n) as s | timewrap 1d",
        "@timestamp,s []",
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-02 00:00:00' | timechart span=6h sum(n) as s | timewrap 1d | append [source=tw | fields n | head 1]",
        r#"@timestamp,s_latest_day,n [["2024-07-01 06:00:00",2,null],["2024-07-01 12:00:00",3,null],[null,null,1]]"#,
    ),
];

#[test]
fn the_commands_answer_as_opensearch_does() {
    check(CASES);
}

#[test]
fn some_answers_are_of_edgewit_alone() {
    check(OWN);
}

fn shown(query: &str) -> Table {
    let query = parse(query).expect("the query reads");
    tests::answer(&query).expect("the query runs").finished()
}

#[test]
fn a_years_months_are_counted_from_one_and_its_quarters_from_zero() {
    let number = |months: i64, size, unit| {
        let at = Instant::of_months(months).expect("a month of our time");
        numbered(at, size, unit)
    };
    // From January 1970: May and June, November and December.
    let halves = [4, 5, 10, 11].map(|month| number(month, 6, 1));
    assert_eq!(halves, [3940, 3941, 3941, 3942]);
    let quarters = [2, 3, 11, 12].map(|month| number(month, 3, 3));
    assert_eq!(quarters, [7880, 7881, 7883, 7884]);
}

#[test]
fn without_an_end_the_periods_are_counted_from_now() {
    let table = shown("source=tw | timechart span=6h sum(n) as s | timewrap 10y");
    let names: Vec<_> = table
        .columns
        .iter()
        .map(|shown| shown.name.as_str())
        .collect();
    assert_eq!(names, ["@timestamp", "s_latest_year"]);

    let table = shown("source=tw | where n = 1 | timechart span=6h sum(n) as s | timewrap 1mon");
    let months = table.columns[1]
        .name
        .strip_prefix("s_")
        .and_then(|name| name.strip_suffix("months_before"));
    // The row is of July 2024.
    assert!(
        months.is_some_and(|months| months.parse::<u32>().is_ok_and(|months| months > 24)),
        "{:?}",
        table.columns[1].name
    );
}

#[test]
fn every_cell_counts() {
    let table = shown("source=fx | fields id, k, n");
    assert_eq!(table.cells(), 9);
}
