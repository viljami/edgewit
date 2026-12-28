use rstest::rstest;

use super::{Options, SHARE, VARIES, WORDS, collapsed, patterns, words};

const OPTIONS: Options = Options {
    share: SHARE,
    words: WORDS,
    samples: 10,
    at_once: 100,
};

// OpenSearch 3.10.1 finds the same in every line below, and shows several marks in a row as one.

/// The patterns of `lines` with how many lines have each.
fn found<'a>(lines: &[&'a str], options: &Options) -> Vec<(String, u64, Vec<&'a str>)> {
    let found = patterns(lines, options).into_iter();
    found
        .map(|found| (found.text, found.count, found.samples))
        .collect()
}

#[rstest]
#[case::address("from /10.1.2.3:80: ok", "from <*IP*> ok")]
#[case::time("at 2024-01-02 03:04:05+01:00 ok", "at <*DATETIME*> ok")]
#[case::id("id 5a7b1c9e-1111-2222-3333-444455556666.", "id <*UUID*>.")]
#[case::long_id("5a7b1c9e-1111-2222-3333-4444555566667", "5<*><*><*>e<*><*><*><*>")]
#[case::hexadecimal("0xfE 0X1", "<*> <*>")]
#[case::letters_and_digits("node12 a1b", "<*> <*>b")]
#[case::long_numbers("123 1234 -12345.6 .5", "123 <*> <*> <*>")]
#[case::between_signs("a=5; b=-6; (7) [8]", "a=<*>; b=<*>; (<*>) [<*>]")]
#[case::signs_of_a_number("a=-+7;", "a=<*>;")]
#[case::after_a_space("a 5;", "a 5;")]
#[case::after_a_letter("a:b5;", "a:<*>;")]
#[case::at_the_end("a=5", "a=5")]
#[case::before_a_letter("a=5b;", "a=5b;")]
#[case::at_the_start("5;", "5;")]
#[case::beside_other_signs("ä5; é=5é", "ä<*>; é=<*>é")]
#[case::numbers_in_a_row("=5=6=", "=<*>=<*>=")]
#[case::commas_and_plus("a,b+c", "a b c")]
#[case::spaces(" a\t b  ", "a b")]
#[case::blank("  ", "")]
fn words_that_vary_by_their_form_are_taken_out(#[case] line: &str, #[case] expected: &str) {
    assert_eq!(words(line).join(" "), expected);
}

#[rstest]
#[case::alone("a", "a")]
#[case::one("a<*>b", "a<*>b")]
#[case::several("a<*><*><*>b<*><*>", "a<*>b<*>")]
fn marks_in_a_row_are_one(#[case] word: &str, #[case] expected: &str) {
    assert_eq!(collapsed(word), expected);
}

#[test]
fn what_varies_among_lines_with_the_most_words_in_common_is_marked() {
    let lines = [
        "user ann logged in",
        "user bob logged in",
        "user eve logged in",
        "disk full",
    ];
    let few = Options {
        words: 3,
        ..OPTIONS
    };
    assert_eq!(
        found(&lines, &few),
        [
            (format!("user {VARIES} logged in"), 3, lines[..3].to_vec()),
            ("disk full".to_owned(), 1, vec!["disk full"]),
        ]
    );
    // With as many words as that, or fewer, each stays.
    let more = Options {
        words: 4,
        ..OPTIONS
    };
    assert_eq!(found(&lines, &more).len(), 4);
}

#[test]
fn words_more_frequent_than_those_in_common_are_marked_where_several_stand() {
    // `a` and `b` stand first in lines whose other words are alike.
    let lines = ["a x y", "a x y", "b x y", "b x y", "a p q", "b p q"];
    let shown: Vec<_> = found(&lines, &OPTIONS)
        .into_iter()
        .map(|(text, count, _)| (text, count))
        .collect();
    assert_eq!(
        shown,
        [
            ("a x y".to_owned(), 2),
            ("b x y".to_owned(), 2),
            ("<*> p q".to_owned(), 2)
        ]
    );
}

#[test]
fn lines_are_compared_so_many_at_a_time() {
    let lines = ["job 1111 done", "job 2222 done", "job 3333 done"];
    for at_once in [1, 2, 3] {
        let options = Options {
            at_once,
            samples: 2,
            ..OPTIONS
        };
        assert_eq!(
            found(&lines, &options),
            [("job <*> done".to_owned(), 3, lines[..2].to_vec())],
            "{at_once}"
        );
    }
}
