use tantivy::DocAddress;

use super::{Best, Found};

fn found(score: f32, text: &str, document: u32) -> Found {
    Found {
        score,
        text: text.to_owned(),
        address: DocAddress::new(0, document),
        global: u64::from(document),
    }
}

/// The texts of `all` that are the best `want`, and how often they were added.
fn best(want: usize, each_text_once: bool, all: &[Found]) -> (Vec<(String, u64)>, usize) {
    let mut best = Best::new(want, each_text_once);
    let mut times = 0;
    loop {
        times += 1;
        for found in all {
            if best.takes(found.score, &found.text) {
                best.add(found.clone());
            } else {
                best.leave_out();
            }
        }
        match best.done() {
            Ok(best) => {
                let shown = best.into_iter().map(|found| (found.text, found.global));
                return (shown.collect(), times);
            }
            Err(wider) => best = wider,
        }
    }
}

fn shown(texts: &[(&str, u64)]) -> Vec<(String, u64)> {
    texts
        .iter()
        .map(|(text, document)| ((*text).to_owned(), *document))
        .collect()
}

#[test]
fn a_higher_score_goes_first_then_the_text_then_the_document() {
    let all = [
        found(1.0, "b", 0),
        found(1.0, "a", 9),
        found(2.0, "c", 3),
        found(1.0, "a", 4),
        // Before it by UTF-16 units, after it by characters.
        found(0.5, "\u{ffff}", 6),
        found(0.5, "\u{10000}", 5),
    ];

    let (best, times) = best(6, false, &all);

    let expected = [
        ("c", 3),
        ("a", 4),
        ("a", 9),
        ("b", 0),
        ("\u{10000}", 5),
        ("\u{ffff}", 6),
    ];
    assert_eq!((best, times), (shown(&expected), 1));
}

/// Too few of the first ones kept are left, so that all are added again.
#[test]
fn many_texts_of_one_document_leave_room_for_others() {
    let mut all: Vec<Found> = (0..20).map(|_| found(5.0, "a", 1)).collect();
    all.push(found(1.0, "b", 2));

    let (best, times) = best(2, false, &all);

    assert_eq!((best, times), (shown(&[("a", 1), ("b", 2)]), 2));
}

#[test]
fn a_text_of_many_documents_is_there_once() {
    let mut all: Vec<Found> = (0..20).map(|document| found(5.0, "a", document)).collect();
    all.push(found(1.0, "b", 99));

    let (best, _) = best(2, true, &all);

    assert_eq!(best, shown(&[("a", 0), ("b", 99)]));
}

#[test]
fn a_full_one_takes_what_goes_first() {
    let mut best = Best::new(1, false);
    for document in 0..4 {
        assert!(best.add(found(2.0, "m", document)));
    }

    assert!(best.takes(2.0, "m") && best.takes(2.0, "a") && best.takes(3.0, "z"));
    assert!(!best.takes(2.0, "n") && !best.takes(1.0, "a"));
    assert!(!best.add(found(2.0, "m", 7)));
    assert!(best.add(found(3.0, "z", 8)));
}
