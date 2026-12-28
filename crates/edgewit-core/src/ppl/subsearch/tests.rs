use rstest::rstest;
use serde_json::{Value, json};

use super::{Ask, Subsearch};
use crate::{
    mapping::FieldType,
    ppl::parser::Query,
    sql::{expression::Expr, rows::Column, subquery::MOST},
};

fn search(ask: Ask) -> Subsearch {
    Subsearch {
        ask,
        query: Query::of_index("b".to_owned()),
    }
}

fn among() -> Ask {
    Ask::In(vec![Expr::Field("n".to_owned())])
}

fn constant(ask: Ask, kind: FieldType, values: Vec<Value>) -> Option<Expr> {
    let columns = [Column::plain("a".to_owned(), kind)];
    let rows = values.into_iter().map(|value| vec![value]).collect();
    let found = search(ask).constant(&columns, rows);
    found.unwrap_or_else(|error| panic!("{error:?}"))
}

#[rstest]
#[case::a_row(vec![Value::Null], true)]
#[case::none(vec![], false)]
fn whether_there_is_a_row_is_a_constant(#[case] values: Vec<Value>, #[case] expected: bool) {
    let found = constant(Ask::Exists, FieldType::Keyword, values);
    assert_eq!(found, Some(Expr::Literal(expected.into())));
}

#[rstest]
#[case::a_text(FieldType::Keyword, json!("x"), Some(Expr::Literal(json!("x"))))]
#[case::a_long(
    FieldType::Long,
    json!(3),
    Some(Expr::Cast(Box::new(Expr::Literal(json!(3))), "long".to_owned()))
)]
#[case::a_null_has_no_type(FieldType::Long, Value::Null, None)]
#[case::a_list(FieldType::Long, json!([1, 2]), None)]
#[case::an_object(FieldType::Long, json!({"x": 1}), None)]
fn a_value_is_a_constant_of_its_type(
    #[case] kind: FieldType,
    #[case] value: Value,
    #[case] expected: Option<Expr>,
) {
    assert_eq!(constant(Ask::Value, kind, vec![value]), expected);
}

#[test]
fn values_are_listed_once() {
    let found = constant(
        among(),
        FieldType::Long,
        vec![json!(2), json!(1), Value::Null, json!(2)],
    );
    let list = [json!(1), json!(2), Value::Null].map(Expr::Literal);
    let expected = Expr::In(Box::new(Expr::Field("n".to_owned())), list.to_vec());
    assert_eq!(found, Some(expected));
}

#[test]
fn more_values_than_a_search_takes_are_no_constant() {
    let values = |count: usize| (0..count).map(Value::from).collect::<Vec<_>>();
    assert!(constant(among(), FieldType::Long, values(MOST)).is_some());
    assert_eq!(constant(among(), FieldType::Long, values(MOST + 1)), None);
    let lists = vec![json!(1), json!([1, 2])];
    assert_eq!(constant(among(), FieldType::Long, lists), None);
}

#[rstest]
#[case::exists(Ask::Exists, Some(1))]
#[case::a_value(Ask::Value, Some(2))]
#[case::values(among(), None)]
fn a_search_reads_as_many_rows_as_tell_the_answer(#[case] ask: Ask, #[case] expected: Option<u64>) {
    assert_eq!(search(ask).most(), expected);
}
