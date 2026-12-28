use super::*;

fn noted(window: usize, used: &[u64]) -> Average {
    let mut average = Average::default();
    average.resize(window);
    for used in used {
        average.note(*used);
    }
    average
}

fn shown(average: &Average) -> (String, bool) {
    (format!("{:?}", average.value()), average.is_full())
}

#[test]
fn the_oldest_search_leaves_a_full_window() {
    let cases: [(&[u64], &str, bool); 4] = [
        (&[], "0.0", false),
        (&[4, 8], "6.0", false),
        (&[4, 8, 6], "6.0", true),
        (&[4, 8, 6, 100], "38.0", true),
    ];
    for (used, value, is_full) in cases {
        let average = noted(3, used);
        assert_eq!(shown(&average), (value.to_owned(), is_full), "{used:?}");
    }
}

#[test]
fn a_window_of_another_size_starts_over() {
    let mut average = noted(2, &[5, 5]);
    average.resize(2);
    assert_eq!(shown(&average), ("5.0".to_owned(), true));
    average.resize(1);
    assert_eq!(shown(&average), ("0.0".to_owned(), false));
}

#[test]
fn a_sum_past_what_a_number_holds_ends_there() {
    let average = noted(3, &[u64::MAX, u64::MAX]);
    assert_eq!(average.sum, u64::MAX);
}

#[test]
fn an_average_is_shown_without_its_fraction() {
    let whole = |used: &[u64]| noted(4, used).whole();
    assert_eq!([whole(&[]), whole(&[7, 8]), whole(&[5, 5, 1])], [0, 7, 3]);
}
