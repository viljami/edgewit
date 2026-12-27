use rstest::rstest;

use super::*;

#[rstest]
#[case::the_first(b"19700101000000Z", Some(0))]
#[case::leap_day(b"20240229235959Z", Some(1_709_251_199))]
#[case::after_a_leap_day(b"20240301000000Z", Some(1_709_251_200))]
#[case::no_leap_year(b"21000301000000Z", Some(4_107_542_400))]
#[case::a_leap_century(b"20000301000001Z", Some(951_868_801))]
#[case::january(b"20260131120000Z", Some(1_769_860_800))]
#[case::december(b"20261226080208Z", Some(1_798_272_128))]
#[case::no_zone(b"20261226080208", None)]
#[case::fraction(b"20261226080208.1Z", None)]
#[case::no_digit(b"2026122608020xZ", None)]
#[case::month(b"20261326080208Z", None)]
#[case::no_month(b"20260026080208Z", None)]
#[case::day(b"20261232080208Z", None)]
#[case::before_1970(b"19691231235959Z", None)]
fn a_time_is_in_seconds(#[case] text: &[u8], #[case] expected: Option<i64>) {
    assert_eq!(seconds(text), expected);
}

#[rstest]
#[case(&[5], Some(5))]
#[case(&[0, 0x80, 3], Some(0x8003))]
#[case(&[0xff], Some(-1))]
#[case(&[0xff, 0x7c], Some(-132))]
#[case(&[], None)]
#[case(&[1; 9], None)]
fn an_integer_has_a_sign(#[case] bytes: &[u8], #[case] expected: Option<i64>) {
    assert_eq!(integer(bytes), expected);
}
