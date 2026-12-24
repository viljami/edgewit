use rstest::rstest;

use super::super::tables::{CLASSIC, STANDARD, START, Tables, UAX_URL_EMAIL};
use super::*;

/// Every token's end and action, and how many steps the scanner took for them. The next token starts `back` units before
/// the end of the one before, when that is longer.
fn scan(
    tables: &'static Tables,
    text: &str,
    max: usize,
    back: usize,
) -> (Vec<(usize, u16)>, usize) {
    let mut scanner = Scanner::new(tables, text);
    let mut found = Vec::new();
    let mut at = 0;
    while let Some((end, action)) = scanner.longest(START, at, max) {
        found.push((end, action));
        at = end.saturating_sub(back).max(at + 1);
        if scanner.classes.get(at) == Some(&HALF) {
            at += 1;
        }
    }
    (found, scanner.steps)
}

/// Texts that could be the start of a long token at each place are not read again from each.
#[rstest]
#[case::classic(&CLASSIC, "a_")]
#[case::classic_address(&CLASSIC, "A-")]
#[case::mail(&UAX_URL_EMAIL, "a!")]
#[case::numbers(&UAX_URL_EMAIL, "1.1.1.1-")]
#[case::hosts(&UAX_URL_EMAIL, "a.com-")]
#[case::mailto(&UAX_URL_EMAIL, "mailto:a@b.")]
fn a_text_is_read_a_few_times(
    #[case] tables: &'static Tables,
    #[case] part: &str,
    #[values(255, 5000, usize::MAX)] max: usize,
    #[values(0, 5)] back: usize,
) {
    let text = part.repeat(2_000);
    let (_, steps) = scan(tables, &text, max, back);
    assert!(steps < 9 * text.len(), "{steps} steps");
}

/// What is remembered changes no token.
#[rstest]
#[case::standard(&STANDARD)]
#[case::classic(&CLASSIC)]
#[case::uax_url_email(&UAX_URL_EMAIL)]
fn tokens_are_those_of_a_scanner_that_forgets(
    #[case] tables: &'static Tables,
    #[values(1, 3, 20, 60, usize::MAX)] max: usize,
    #[values(0, 9)] back: usize,
) {
    let parts = [
        "a", "1", ".", "-", "_", "@", "a.com", "mailto:", "http://", "/", ":", "é", "中", "😀",
        "co", " ", "b", "'",
    ];
    let mut seed = 7_usize;
    for _ in 0..20 {
        // Few parts at a time, so that they repeat.
        let few: Vec<&str> = (0..4)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) % (1 << 31);
                parts[(seed >> 8) % parts.len()]
            })
            .collect();
        let text: String = (0..80)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) % (1 << 31);
                few[(seed >> 8) % few.len()]
            })
            .collect();
        same_as_fresh(tables, &text, max, back);
    }
}

/// Characters of two units, where the next scan starts before the end of the last.
#[test]
fn halves_are_not_mixed_up() {
    let text = "http://a.b/".to_owned() + &"😀x".repeat(30);
    for back in 0..20 {
        same_as_fresh(&UAX_URL_EMAIL, &text, usize::MAX, back);
    }
}

fn same_as_fresh(tables: &'static Tables, text: &str, max: usize, back: usize) {
    let (found, _) = scan(tables, text, max, back);
    let mut at = 0;
    for one in &found {
        let mut fresh = Scanner::new(tables, text);
        assert_eq!(
            fresh.longest(START, at, max),
            Some(*one),
            "at {at} of {text}"
        );
        at = one.0.saturating_sub(back).max(at + 1);
        if fresh.classes.get(at) == Some(&HALF) {
            at += 1;
        }
    }
    assert_eq!(Scanner::new(tables, text).longest(START, at, max), None);
}

#[test]
fn units_are_those_of_utf_16() {
    let mut scanner = Scanner::new(&UAX_URL_EMAIL, "é😀b");
    assert_eq!(scanner.classes.len(), 4);
    assert_eq!(scanner.classes[2], HALF);
    assert_eq!(
        [1, 2, 3, 4].map(|count| scanner.after(0, count)),
        [1, 3, 4, 4]
    );
    assert_eq!(scanner.after(1, 1), 3);
    assert_eq!([4, 3, 1, 0].map(|end| scanner.before(end)), [3, 1, 0, 0]);
    assert_eq!([0, 1, 3, 4].map(|unit| scanner.byte(unit)), [0, 2, 6, 7]);
    // Half a character is not read.
    assert_eq!(scanner.longest(START, 1, 1), None);
}

#[test]
fn a_path_has_a_place_for_each_unit() {
    let mut path = Path::default();
    path.push(5, 50);
    path.push(7, 70);
    path.push(8, 80);
    assert_eq!((path.from, path.end()), (5, Some((8, 80))));

    path.start_with(&[(2, 20), (4, 40), (6, 60)], 7);
    assert_eq!(path.from, 2);
    assert_eq!(path.states, [20, NONE, 40, NONE, 60, 70, 80]);
    assert!(path.goes_through(4, 40));
    assert!(!path.goes_through(4, 50));
    assert!(!path.goes_through(1, 20));
}
