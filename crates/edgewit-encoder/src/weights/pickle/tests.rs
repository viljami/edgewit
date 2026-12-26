//! Pickles, written by hand and as Python writes them.

use rstest::rstest;

use super::*;

fn list(items: &[Value]) -> Value {
    Value::List(Rc::new(items.to_vec()))
}

fn text(text: &str) -> Value {
    Value::Text(text.into())
}

fn number(number: i64) -> Value {
    Value::Number(number)
}

#[rstest]
#[case::none(b"\x80\x02N.", Value::None)]
#[case::yes(b"\x88.", Value::Bool(true))]
#[case::no(b"\x89.", Value::Bool(false))]
#[case::one_byte(b"K\xff.", number(255))]
#[case::two_bytes(b"M\x00\x01.", number(256))]
#[case::four_bytes(b"J\xfe\xff\xff\xff.", number(-2))]
#[case::long(b"\x8a\x05\x00\x00\x00\x00\x01.", number(1 << 32))]
#[case::negative_long(b"\x8a\x01\xff.", number(-1))]
#[case::zero(b"\x8a\x00.", number(0))]
#[case::fraction(b"G\x3f\xf8\x00\x00\x00\x00\x00\x00.", Value::Fraction(1.5))]
#[case::text(b"X\x02\x00\x00\x00hi.", text("hi"))]
#[case::class(b"ca.b\nC\n.", Value::Global("a.b.C".into()))]
#[case::empty(b")].", list(&[]))]
#[case::one(b"K\x01\x85.", list(&[number(1)]))]
#[case::three(b"K\x01K\x02K\x03\x87.", list(&[number(1), number(2), number(3)]))]
#[case::since_a_mark(b"K\x09(K\x01K\x02t.", list(&[number(1), number(2)]))]
#[case::appended(b"]K\x01a(K\x02K\x03e.", list(&[number(1), number(2), number(3)]))]
#[case::pairs(
    b"}K\x01Ns(K\x02NK\x03Nu.",
    Value::Dict(Rc::new(vec![(number(1), Value::None), (number(2), Value::None), (number(3), Value::None)]))
)]
#[case::outside(b"K\x01Q.", Value::Outside(Rc::new(number(1))))]
#[case::call(b"ca\nb\n)R.", Value::Made { by: "a.b".into(), of: Rc::new(list(&[])) })]
#[case::state(b"ca\nb\n)\x81K\x01b.", Value::Made { by: "a.b".into(), of: Rc::new(number(1)) })]
#[case::kept(b"K\x01q\x05K\x02r\x06\x00\x00\x00h\x05j\x06\x00\x00\x00\x87.", list(&[number(2), number(1), number(2)]))]
fn a_pickle_holds_values(#[case] bytes: &[u8], #[case] expected: Value) {
    assert_eq!(read(bytes), Some(expected));
}

#[rstest]
#[case::nothing(b"")]
#[case::no_end(b"N")]
#[case::empty_stack(b".")]
#[case::unknown_step(b"\xff.")]
#[case::too_few(b"K\x01\x86.")]
#[case::no_mark(b"t.")]
#[case::mark_above_the_stack(b"NN(\x86\x85t.")]
#[case::appended_to_a_number(b"K\x01K\x02a.")]
#[case::pair_in_a_list(b"]K\x01K\x02s.")]
#[case::made_by_a_number(b"K\x01)R.")]
#[case::never_kept(b"h\x01.")]
#[case::too_long_a_number(b"\x8a\x09\x01\x01\x01\x01\x01\x01\x01\x01\x01.")]
#[case::cut_off(b"X\x09\x00\x00\x00hi.")]
fn a_damaged_pickle_is_nothing(#[case] bytes: &[u8]) {
    assert_eq!(read(bytes), None);
}

#[rstest]
#[case::tuples(b"N", b"\x85")]
#[case::outside(b"N", b"Q")]
#[case::lists(b"N", b"q\x00]h\x00a")]
#[case::pairs(b"N", b"q\x00}Nh\x00s")]
#[case::objects(b"N", b"q\x00ca\nb\nh\x00R")]
fn values_are_only_so_deep_in_each_other(#[case] start: &[u8], #[case] step: &[u8]) {
    let nested = |count: usize| read(&[start, &step.repeat(count), b"."].concat());
    assert!(nested(200).is_some());
    assert_eq!(nested(201), None);
    assert_eq!(nested(100_000), None);
}

#[test]
fn sizes_are_whole_and_not_negative() {
    assert_eq!(list(&[number(2), number(0)]).sizes(), Some(vec![2, 0]));
    assert_eq!(list(&[number(2), number(-1)]).sizes(), None);
    assert_eq!(number(2).sizes(), None);
    assert_eq!(text("2").size(), None);
}

#[test]
fn a_text_or_a_name_is_a_text() {
    assert_eq!(text("a").text(), Some("a"));
    assert_eq!(Value::Global("a.b".into()).text(), Some("a.b"));
    assert_eq!(number(1).text(), None);
}
