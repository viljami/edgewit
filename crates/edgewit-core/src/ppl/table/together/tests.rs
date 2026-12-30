use rstest::rstest;
use serde_json::{Value, json};

use super::{Kind, size_of_row, widened, wider};
use crate::{
    mapping::{FieldType, Mappings},
    ppl::table::{Table, tests::check},
};

/// Queries and what they show, as OpenSearch 3.10 answers them, but for the order of the rows (ADR 0409).
const SHOWN: &[(&str, &str)] = &[
    (
        "source=rows | fields id, k | append [source=colors | fields id, k]",
        r#"id,k [[1,"red"],[2,"blue"],[3,"red"],[4,null],[5,"blue"],[1,"red"],[2,"red"],[3,"green"],[4,null]]"#,
    ),
    (
        "source=rows | fields id, k | append [source=colors | fields id, hex]",
        r#"id,k,hex [[1,"red",null],[2,"blue",null],[3,"red",null],[4,null,null],[5,"blue",null],[1,null,"f00"],[2,null,"e00"],[3,null,"0f0"],[4,null,"000"]]"#,
    ),
    (
        "source=rows | fields id, k | append [ | fields id, hex]",
        r#"id,k [[1,"red"],[2,"blue"],[3,"red"],[4,null],[5,"blue"]]"#,
    ),
    (
        "source=rows | fields id, k | append [ ]",
        r#"id,k [[1,"red"],[2,"blue"],[3,"red"],[4,null],[5,"blue"]]"#,
    ),
    (
        "source=rows | fields id, k | append [source=colors]",
        r#"id,k,hex,n,w [[1,"red",null,null,null],[2,"blue",null,null,null],[3,"red",null,null,null],[4,null,null,null,null],[5,"blue",null,null,null],[1,"red","f00",100,1.5],[2,"red","e00",101,null],[3,"green","0f0",102,2.5],[4,null,"000",1,null]]"#,
    ),
    (
        "source=rows | fields id, k | append [source=numbers | fields id, k]",
        "IllegalArgumentException: Unable to process column 'k' due to incompatible types: 'VARCHAR' and 'BIGINT'",
    ),
    (
        "source=rows | fields id, k | append [source=numbers | fields k]",
        "IllegalArgumentException: Unable to process column 'k' due to incompatible types: 'VARCHAR' and 'BIGINT'",
    ),
    (
        "source=rows | fields id, n | append [source=colors | fields w | rename w as n]",
        "IllegalArgumentException: Unable to process column 'n' due to incompatible types: 'BIGINT' and 'DOUBLE'",
    ),
    (
        "source=rows | fields id, n | append [source=colors | fields zz]",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=rows | fields id, n | append [source=colors | where id > 99 | fields n]",
        "id,n [[1,5],[2,null],[3,7],[4,1],[5,9]]",
    ),
    (
        "source=rows | stats count() as c by k | append [source=colors | stats sum(n) as s by k]",
        r#"c,k,s [[1,null,null],[2,"blue",null],[2,"red",null],[null,null,1],[null,"green",102],[null,"red",201]]"#,
    ),
    (
        "source=rows | stats count() as c by k | append [source=colors | stats count() as c]",
        r#"c,k [[1,null],[2,"blue"],[2,"red"],[4,null]]"#,
    ),
    (
        "source=rows | fields id | append [source=colors | fields id | append [source=numbers | fields id]]",
        "id [[1],[2],[3],[4],[5],[1],[2],[3],[4],[1],[9]]",
    ),
    (
        "source=rows | sort - id | fields id | append [source=colors | sort - id | fields id] | head 7",
        "id [[5],[4],[3],[2],[1],[4],[3]]",
    ),
    (
        "source=rows | fields id | append [source=colors | fields id] | where id < 3",
        "id [[1],[2],[1],[2]]",
    ),
    (
        "source=rows | fields id | append [source=colors | fields id] | stats count() by id",
        "count(),id [[2,1],[2,2],[2,3],[2,4],[1,5]]",
    ),
    (
        "source=rows | fields id, k | appendpipe [stats count() as c by k]",
        r#"id,k,c [[1,"red",null],[2,"blue",null],[3,"red",null],[4,null,null],[5,"blue",null],[null,null,1],[null,"blue",2],[null,"red",2]]"#,
    ),
    (
        "source=rows | fields id, k | appendpipe [stats sum(id) as id]",
        "IllegalArgumentException: Unable to process column 'id' due to incompatible types: 'INTEGER' and 'BIGINT'",
    ),
    (
        "source=rows | fields id, k | appendpipe [where id > 3]",
        r#"id,k [[1,"red"],[2,"blue"],[3,"red"],[4,null],[5,"blue"],[4,null],[5,"blue"]]"#,
    ),
    (
        "source=rows | fields id, k | appendpipe [stats count() as c | appendpipe [eval c = c + 1]]",
        r#"id,k,c [[1,"red",null],[2,"blue",null],[3,"red",null],[4,null,null],[5,"blue",null],[null,null,5],[null,null,6]]"#,
    ),
    (
        "source=rows | fields id, k | appendpipe [append [source=colors | fields id]]",
        r#"id,k [[1,"red"],[2,"blue"],[3,"red"],[4,null],[5,"blue"],[1,"red"],[2,"blue"],[3,"red"],[4,null],[5,"blue"],[1,null],[2,null],[3,null],[4,null]]"#,
    ),
    (
        "source=rows | fields id, k | appendcol [fields n]",
        r#"id,k,n [[1,"red",5],[2,"blue",null],[3,"red",7],[4,null,1],[5,"blue",9]]"#,
    ),
    (
        "source=rows | fields id, k | appendcol [stats count() by k]",
        r#"id,k,count() [[1,"red",1],[2,"blue",2],[3,"red",2],[4,null,null],[5,"blue",null]]"#,
    ),
    (
        "source=rows | fields id, k | appendcol [stats count() as c by k]",
        r#"id,k,c [[1,"red",1],[2,"blue",2],[3,"red",2],[4,null,null],[5,"blue",null]]"#,
    ),
    (
        "source=rows | fields id, k | appendcol [stats count() as c by k | fields c]",
        r#"id,k,c [[1,"red",1],[2,"blue",2],[3,"red",2],[4,null,null],[5,"blue",null]]"#,
    ),
    (
        "source=rows | fields id, k | appendcol override=true [stats count() as c by k]",
        r#"id,k,c [[1,null,1],[2,"blue",2],[3,"red",2],[4,null,null],[5,"blue",null]]"#,
    ),
    (
        "source=rows | fields id, k | appendcol override=false [fields k]",
        r#"id,k [[1,"red"],[2,"blue"],[3,"red"],[4,null],[5,"blue"]]"#,
    ),
    (
        "source=rows | fields id, k | appendcol override=true [fields k | head 2]",
        r#"id,k [[1,"red"],[2,"blue"],[3,"red"],[4,null],[5,"blue"]]"#,
    ),
    (
        "source=rows | stats count() as c by k | appendcol [stats avg(n) as a by k]",
        r#"c,k,a [[1,null,1.0],[2,"blue",9.0],[2,"red",6.0]]"#,
    ),
    (
        "source=rows | stats count() as c by k | appendcol [stats avg(n) as a by k | fields a]",
        r#"c,k,a [[1,null,1.0],[2,"blue",9.0],[2,"red",6.0]]"#,
    ),
    (
        "source=rows | head 2 | fields id | appendcol [fields n]",
        "id,n [[1,5],[2,null],[null,7],[null,1],[null,9]]",
    ),
    (
        "source=rows | where id > 3 | fields id | appendcol [fields n]",
        "id,n [[4,5],[5,null],[null,7],[null,1],[null,9]]",
    ),
    (
        "source=rows | fields id | appendcol [where n > 5 | fields n]",
        "id,n [[1,7],[2,9],[3,null],[4,null],[5,null]]",
    ),
    (
        "source=rows | fields id | appendcol [fields zz]",
        "IllegalArgumentException: Field [zz] not found.",
    ),
    (
        "source=rows | fields id | appendcol override=true [fields id | sort - id]",
        "id [[5],[4],[3],[2],[1]]",
    ),
    (
        "source=rows | fields id | sort - id | appendcol [sort - n | fields n]",
        "id,n [[5,9],[4,7],[3,5],[2,1],[1,null]]",
    ),
    (
        "| multisearch [source=rows | fields id] [source=colors | fields id]",
        "id [[1],[2],[3],[4],[5],[1],[2],[3],[4]]",
    ),
    (
        "| multisearch [search source=rows | fields id, k] [source=colors | fields id, hex]",
        r#"id,k,hex [[1,"red",null],[2,"blue",null],[3,"red",null],[4,null,null],[5,"blue",null],[1,null,"f00"],[2,null,"e00"],[3,null,"0f0"],[4,null,"000"]]"#,
    ),
    (
        "| multisearch [source=first] [source=second]",
        r#"v,@timestamp,u [[4,null,"y"],[3,"2024-01-03 10:00:00",null],[2,"2024-01-02 10:00:00","x"],[1,"2024-01-01 10:00:00",null]]"#,
    ),
    (
        "| multisearch [source=first] [source=second] | head 2",
        r#"v,@timestamp,u [[4,null,"y"],[3,"2024-01-03 10:00:00",null]]"#,
    ),
    (
        "| multisearch [source=first] [source=second] | stats count() as c",
        "c [[4]]",
    ),
    (
        "| multisearch [source=first | fields v] [source=second | fields v]",
        "v [[1],[3],[2],[4]]",
    ),
    (
        "| multisearch [source=rows | fields id, k] [source=numbers | fields id, k]",
        "IllegalArgumentException: Unable to process column 'k' due to incompatible types: 'VARCHAR' and 'BIGINT'",
    ),
    (
        "multisearch [source=rows | fields id] [source=colors | fields id]",
        "id [[1],[2],[3],[4],[5],[1],[2],[3],[4]]",
    ),
    (
        "source=rows | fields id | union [source=colors | fields id]",
        "id [[1],[2],[3],[4],[5],[1],[2],[3],[4]]",
    ),
    (
        "source=rows | fields id | union colors",
        r#"id,hex,k,n,w [[1,null,null,null,null],[2,null,null,null,null],[3,null,null,null,null],[4,null,null,null,null],[5,null,null,null,null],[1,"f00","red",100,1.5],[2,"e00","red",101,null],[3,"0f0","green",102,2.5],[4,"000",null,1,null]]"#,
    ),
    (
        "source=rows | fields id | union [source=colors | fields id], [source=numbers | fields id]",
        "id [[1],[2],[3],[4],[5],[1],[2],[3],[4],[1],[9]]",
    ),
    (
        "source=rows | fields id | union [source=colors | fields id] [source=numbers | fields id]",
        "id [[1],[2],[3],[4],[5],[1],[2],[3],[4],[1],[9]]",
    ),
    (
        "source=rows | fields id | union maxout=6 [source=colors | fields id]",
        "id [[1],[2],[3],[4],[5],[1]]",
    ),
    (
        "source=rows | fields id | union maxout=0 [source=colors | fields id]",
        "id []",
    ),
    (
        "source=rows | fields id, k | union [source=numbers | fields id, k]",
        r#"id,k [[1,"red"],[2,"blue"],[3,"red"],[4,null],[5,"blue"],[1,"7"],[9,"8"]]"#,
    ),
    (
        "source=rows | fields id | union [source=colors | fields hex]",
        r#"id,hex [[1,null],[2,null],[3,null],[4,null],[5,null],[null,"f00"],[null,"e00"],[null,"0f0"],[null,"000"]]"#,
    ),
    (
        "union colors, numbers",
        r#"hex,id,k,n,w,z [["f00",1,"red",100,1.5,null],["e00",2,"red",101,null,null],["0f0",3,"green",102,2.5,null],["000",4,null,1,null,null],[null,1,"7",null,null,"a"],[null,9,"8",null,null,"b"]]"#,
    ),
    (
        "| union colors, numbers",
        r#"hex,id,k,n,w,z [["f00",1,"red",100,1.5,null],["e00",2,"red",101,null,null],["0f0",3,"green",102,2.5,null],["000",4,null,1,null,null],[null,1,"7",null,null,"a"],[null,9,"8",null,null,"b"]]"#,
    ),
    (
        "| union [source=colors | fields id], [source=numbers | fields id]",
        "id [[1],[2],[3],[4],[1],[9]]",
    ),
    (
        "| union colors",
        "IllegalArgumentException: Union command requires at least two datasets. Provided: 1",
    ),
    (
        "| union first, second",
        r#"v,@timestamp,u [[1,"2024-01-01 10:00:00",null],[3,"2024-01-03 10:00:00",null],[2,"2024-01-02 10:00:00","x"],[4,null,"y"]]"#,
    ),
    (
        "source=rows | where id > 3 | fields id | appendcol [fields n]",
        "id,n [[4,5],[5,null],[null,7],[null,1],[null,9]]",
    ),
    (
        "source=rows | fields id, ts | append [source=colors | rename k as ts | fields ts]",
        r#"id,ts [[1,"2024-01-01 10:00:00"],[2,"2024-01-02 10:00:00"],[3,"2024-01-03 10:00:00"],[4,"2024-01-04 10:00:00"],[5,"2024-01-05 10:00:00"],[null,"red"],[null,"red"],[null,"green"],[null,null]]"#,
    ),
    (
        "source=rows | fields id | union [source=rows | fields ts | rename ts as id]",
        r#"id [["1"],["2"],["3"],["4"],["5"],["2024-01-01 10:00:00"],["2024-01-02 10:00:00"],["2024-01-03 10:00:00"],["2024-01-04 10:00:00"],["2024-01-05 10:00:00"]]"#,
    ),
    (
        "source=rows | fields b | union [source=rows | fields n | rename n as b]",
        r#"b [["TRUE"],["FALSE"],[null],["TRUE"],["FALSE"],["5"],[null],["7"],["1"],["9"]]"#,
    ),
    (
        "source=rows | fields b | union [source=colors | fields k | rename k as b]",
        r#"b [["TRUE"],["FALSE"],[null],["TRUE"],["FALSE"],["red"],["red"],["green"],[null]]"#,
    ),
    (
        "source=rows | fields p | union [source=colors | fields k | rename k as p]",
        r#"p [["1.5"],["2.25"],[null],["4.0"],["0.5"],["red"],["red"],["green"],[null]]"#,
    ),
    (
        "source=rows | fields n | union [source=rows | fields id | rename id as n]",
        "n [[5],[null],[7],[1],[9],[1],[2],[3],[4],[5]]",
    ),
    (
        "source=rows | fields id | union [source=colors | eval id = null | fields id]",
        "IllegalArgumentException: Field [null] not found.",
    ),
    (
        "source=rows | fields id | append [source=colors | eval id = null | fields id]",
        "IllegalArgumentException: Field [null] not found.",
    ),
    (
        "source=rows | fields id, k | appendpipe [ | stats count()]",
        r#"id,k,count() [[1,"red",null],[2,"blue",null],[3,"red",null],[4,null,null],[5,"blue",null],[null,null,5]]"#,
    ),
    (
        "source=rows | head 1 | fields id | appendcol [stats count() as id]",
        "id [[1]]",
    ),
    (
        "source=rows | head 1 | fields id | appendcol override=true [stats count() as id]",
        "id [[5]]",
    ),
    (
        "| union colors [source=numbers]",
        r#"hex,id,k,n,w,z [["f00",1,"red",100,1.5,null],["e00",2,"red",101,null,null],["0f0",3,"green",102,2.5,null],["000",4,null,1,null,null],[null,1,"7",null,null,"a"],[null,9,"8",null,null,"b"]]"#,
    ),
    (
        "| union maxout=2 colors, numbers",
        r#"hex,id,k,n,w,z [["f00",1,"red",100,1.5,null],["e00",2,"red",101,null,null]]"#,
    ),
    (
        "| multisearch [source=first] [source=second] | reverse",
        r#"v,@timestamp,u [[1,"2024-01-01 10:00:00",null],[2,"2024-01-02 10:00:00","x"],[3,"2024-01-03 10:00:00",null],[4,null,"y"]]"#,
    ),
    (
        "source=rows | fields id | append [source=colors | fields id] | reverse",
        "id [[1],[2],[3],[4],[5],[1],[2],[3],[4]]",
    ),
    (
        "source=rows | sort id | fields id | append [source=colors | fields id] | reverse",
        "id [[1],[2],[3],[4],[5],[1],[2],[3],[4]]",
    ),
    (
        "source=rows | sort - id | fields id | append [source=colors | sort - id | fields id] | reverse",
        "id [[5],[4],[3],[2],[1],[4],[3],[2],[1]]",
    ),
];

#[test]
fn the_rows_of_several_searches() {
    check(SHOWN);
}

/// The kind of a field of the type `name`, an object for `object`.
fn kind(name: &str) -> Kind {
    let mappings = Mappings::parse(&json!({"properties": {
        "keyword": {"type": "keyword"}, "long": {"type": "long"}, "double": {"type": "double"},
        "boolean": {"type": "boolean"}, "object": {"properties": {"a": {"type": "long"}}},
    }}));
    let table = Table::of_sources(&mappings.unwrap_or_default(), &[]);
    let field = table.columns.into_iter().find(|field| field.name == name);
    field.map_or_else(|| FieldType::Keyword.into(), |field| field.kind)
}

#[rstest]
#[case::the_wider_number("long", "double", Some("double"))]
#[case::the_wider_number_first("double", "long", Some("double"))]
#[case::else_a_text("long", "boolean", Some("keyword"))]
#[case::an_object("object", "long", None)]
#[case::an_object_last("keyword", "object", None)]
fn two_types_in_one_column(
    #[case] left: &str,
    #[case] right: &str,
    #[case] expected: Option<&str>,
) {
    let found = wider("x", &kind(left), &kind(right)).ok();
    let core = |kind: &Kind| kind.core().to_owned();
    assert_eq!(
        found.as_ref().map(core),
        expected.map(|name| core(&kind(name)))
    );
}

#[rstest]
#[case::null(Value::Null, "long", "keyword", Value::Null)]
#[case::the_same_type(json!(5), "long", "long", json!(5))]
#[case::a_number_as_text(json!(5), "long", "keyword", json!("5"))]
#[case::a_flag_as_text(json!(true), "boolean", "keyword", json!("TRUE"))]
#[case::a_wider_number(json!(5), "long", "double", json!(5.0))]
fn a_value_in_a_wider_column(
    #[case] value: Value,
    #[case] from: &str,
    #[case] to: &str,
    #[case] expected: Value,
) {
    assert_eq!(widened(value, &kind(from), &kind(to)), expected);
}

#[test]
fn a_table_knows_how_much_it_holds() {
    let row = json!({"k": "some text"});
    let table = Table::of_sources(&Mappings::default(), &[row.clone(), row]);
    assert_eq!((table.len(), table.is_empty()), (2, false));
    assert!(Table::empty().is_empty());
    let sizes = table.rows.iter().map(size_of_row);
    assert_eq!(table.size(), sizes.sum::<usize>());
    assert!(size_of_row(&table.rows[0]) >= "some text".len());
}
