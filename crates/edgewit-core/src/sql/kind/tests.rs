use rstest::rstest;

use super::{Kind, distance};
use crate::mapping::FieldType;

#[rstest]
#[case::the_same("LONG", "LONG", Some(0))]
#[case::null_for_anything("UNDEFINED", "DATE", Some(0))]
#[case::a_wider_number("INTEGER", "DOUBLE", Some(3))]
#[case::a_narrower_number("DOUBLE", "INTEGER", None)]
#[case::text_for_a_date("STRING", "TIMESTAMP", Some(1))]
#[case::text_for_a_number("STRING", "INTEGER", None)]
#[case::a_date_for_a_timestamp("DATE", "TIMESTAMP", Some(1))]
#[case::a_timestamp_for_a_date("TIMESTAMP", "DATE", None)]
#[case::a_time_for_a_date("TIME", "DATE", None)]
fn one_type_stands_for_another(#[case] from: &str, #[case] to: &str, #[case] far: Option<usize>) {
    assert_eq!(distance(from, to), far);
}

#[rstest]
#[case(FieldType::Byte.into(), "BYTE", Some(0), true)]
#[case(FieldType::Long.into(), "LONG", Some(3), true)]
#[case(FieldType::Float.into(), "FLOAT", Some(4), false)]
#[case(FieldType::Keyword.into(), "STRING", None, false)]
#[case(Kind::Undefined, "UNDEFINED", None, false)]
fn numbers_have_a_rank(
    #[case] kind: Kind,
    #[case] core: &str,
    #[case] rank: Option<usize>,
    #[case] is_whole: bool,
) {
    assert_eq!(
        (kind.core(), kind.rank(), kind.is_whole()),
        (core, rank, is_whole)
    );
}

#[test]
fn a_core_name_names_a_type_of_that_name() {
    for name in [
        "BYTE", "SHORT", "INTEGER", "LONG", "FLOAT", "DOUBLE", "STRING", "BOOLEAN", "IP", "DATE",
        "TIME",
    ] {
        assert_eq!(Kind::of_core(name).map(|kind| kind.core()), Some(name));
    }
    assert_eq!(Kind::of_core("TIMESTAMP"), Some(Kind::TIMESTAMP));
    assert_eq!(Kind::of_core("STRUCT"), None);
}

#[test]
fn dates_and_times_are_temporal() {
    let temporal = [Kind::Date, Kind::Time, Kind::TIMESTAMP].map(|kind| kind.is_temporal());

    assert_eq!(temporal, [true; 3]);
    assert!(!Kind::Interval.is_temporal());
}

#[test]
fn each_value_of_nested_objects_is_an_object() {
    assert_eq!(Kind::Parts.element().name(), "object");
    assert_eq!(Kind::list(Kind::Date).element(), Kind::Date);
    assert_eq!(Kind::Date.element(), Kind::Undefined);
}
