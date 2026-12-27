use rstest::rstest;

use super::*;
use crate::error::told::told;

const FEW: &[u8] = &[4, 0, 2, 0, 0, 0, 2, 0, 0, 0, 4];

#[test]
fn codes_are_written_as_they_are_read() {
    let few = Stored {
        precision: 4,
        held: Held::Codes(BTreeSet::from([2, 4])),
    };
    assert_eq!(few.write(), FEW);
    assert_eq!(Stored::read(FEW), Ok(few.clone()));
    assert_eq!(
        Stored::read(&[FEW, b"more"].concat()),
        Ok(few.clone()),
        "Java's buffer has more behind it"
    );
    assert_eq!(few.text(), "BAACAAAAAgAAAAQ=");
    assert_eq!(Stored::of_text("BAACAAAAAgAAAAQ="), Some(few));
    assert_eq!(Stored::of_text("BAACAAAAAgAAAAQ"), None);
}

#[rstest]
#[case::one_byte(127, &[127])]
#[case::two_bytes(128, &[0x80, 1])]
#[case::three_hundred(300, &[0xac, 2])]
fn codes_are_counted_in_groups_of_seven_bits(#[case] count: u32, #[case] shown: &[u8]) {
    let many = Stored {
        precision: 14,
        held: Held::Codes((1..=count).collect()),
    };
    let bytes = many.write();
    let codes: Vec<u8> = (1..=count).flat_map(u32::to_be_bytes).collect();
    assert_eq!(bytes, [&[14, 0], shown, &codes].concat());
    assert_eq!(Stored::read(&bytes), Ok(many));
}

#[test]
fn registers_are_written_as_they_are_read() {
    let ranks: Vec<u8> = (0..16).collect();
    let bytes = [&[4, 1], &ranks[..]].concat();
    let registers = Stored {
        precision: 4,
        held: Held::Registers(ranks),
    };
    assert_eq!(registers.write(), bytes);
    assert_eq!(Stored::read(&bytes), Ok(registers));
}

/// A register of a sketch of precision 4 ranks 60 zeros at most.
#[test]
fn ranks_that_no_hash_has_are_cut() {
    let mut bytes = vec![0; 18];
    bytes[..7].copy_from_slice(&[4, 1, 61, 62, 127, 128, 255]);
    let held = Stored::read(&bytes).unwrap().held;
    let Held::Registers(ranks) = held else {
        panic!("{held:?}");
    };
    assert_eq!(ranks[..6], [61, 61, 61, 0, 0, 0]);
}

#[rstest]
#[case::nothing(&[], None)]
#[case::precision_alone(&[4], None)]
#[case::no_count(&[4, 0], None)]
#[case::half_a_code(&[4, 0, 1, 0, 0], None)]
#[case::one_register_short(&[4, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], None)]
#[case::endless(&[0x84], None)]
#[case::kind(&[4, 2], Some("illegal_state_exception unexpected byte [0x02]"))]
#[case::too_rough(&[3, 0, 0], Some("illegal_argument_exception precision must be >= 4"))]
#[case::too_rough_registers(&[3, 1, 0], Some("illegal_argument_exception precision must be >= 4"))]
#[case::too_fine(&[19, 0, 0], Some("illegal_argument_exception precision must be <= 18"))]
#[case::too_many(&[4, 0, 0x80, 0x80, 0x80, 0x80, 8], Some("arithmetic_exception integer overflow"))]
fn what_is_no_sketch_is_told(#[case] bytes: &[u8], #[case] expected: Option<&str>) {
    let found = match Stored::read(bytes).unwrap_err() {
        Broken::Short => None,
        Broken::Wrong(error) => Some(told(&error)),
    };
    assert_eq!(found.as_deref(), expected);
}

/// A code stands for the register and the rank that the hash has itself.
#[rstest]
#[case::bits_at_once(0xffff_ffff_ffff_ffff)]
#[case::one_zero(0x07ff_0000_0000_0000)]
#[case::last_kept_bit(0x0000_0080_0000_0000)]
#[case::first_lost_bit(0x0000_0040_0000_0000)]
#[case::register_alone(0xf000_0000_0000_0000)]
#[case::last_bit(1)]
#[case::nothing(0)]
fn codes_stand_for_their_hashes(#[case] hash: u64) {
    for precision in PRECISIONS {
        let code = encode(hash, precision);
        assert_ne!(code, 0, "{precision}");
        assert_eq!(
            place_of(code, precision),
            place(hash, precision),
            "{precision}"
        );
    }
}

#[rstest]
#[case::first(0, 4, (0, 61))]
#[case::last(u64::MAX, 4, (15, 1))]
#[case::ranked(0x1010_0000_0000_0000, 4, (1, 8))]
#[case::finest(1 << 46, 18, (1, 47))]
fn hashes_have_places(#[case] hash: u64, #[case] precision: u32, #[case] expected: (usize, u8)) {
    assert_eq!(place(hash, precision), expected);
}
