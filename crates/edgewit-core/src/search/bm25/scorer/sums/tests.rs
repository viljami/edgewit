use super::*;

/// Everything `sums` holds from `from` on.
fn all(sums: &Sums, mut from: DocId) -> Vec<(DocId, f64)> {
    let mut found = Vec::new();
    while let Some((doc, sum)) = sums.next(from) {
        found.push((doc, sum));
        from = doc + 1;
    }
    found
}

#[test]
fn scores_add_up_and_documents_come_in_order() {
    let mut sums = Sums::new();
    assert_eq!(all(&sums, 0), []);
    sums.start(100, 300);
    for (doc, score) in [(299, 1.0), (100, 2.0), (163, 4.0), (164, 0.0), (100, 0.5)] {
        sums.add(doc, score);
    }
    let every = [(100, 2.5), (163, 4.0), (164, 0.0), (299, 1.0)];
    assert_eq!(all(&sums, 0), every);
    assert_eq!(all(&sums, 101), every[1..]);
    assert_eq!(all(&sums, 164), every[2..]);
    assert_eq!(all(&sums, 300), []);
    assert_eq!(sums.end(), 300);
}

#[test]
fn a_new_stretch_forgets_the_last() {
    let mut sums = Sums::new();
    sums.start(0, 64);
    sums.add(5, 1.0);
    sums.start(0, Sums::LONGEST);
    assert_eq!(all(&sums, 0), []);
    sums.add(5, 2.0);
    sums.add(Sums::LONGEST - 1, 1.0);
    assert_eq!(all(&sums, 0), [(5, 2.0), (Sums::LONGEST - 1, 1.0)]);
}
