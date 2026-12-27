//! Tests of every value of a document, one by one, for documents whose values stand for the objects of a `nested` field.

use tantivy::DocId;

use super::{Columns, Num, Test, passes, texts};

/// Tests of which a value must pass one, as one segment has them.
pub struct Tests(Vec<Test>);

impl Tests {
    #[must_use]
    pub fn of(columns: &Columns, tests: &[Test]) -> Self {
        let tests = tests.iter().cloned();
        Self(tests.map(|test| texts::in_segment(columns, test)).collect())
    }

    /// Whether a value of `doc` passes.
    #[must_use]
    pub fn any(&self, columns: &Columns, doc: DocId) -> bool {
        self.0.iter().any(|test| columns.any(doc, test))
    }

    /// Which of the values of `doc`, at most 64, pass: a bit for each.
    #[must_use]
    pub fn met(&self, columns: &Columns, doc: DocId) -> u64 {
        let any = |test: &dyn Fn(&Test) -> bool| self.0.iter().any(test);
        let numbers = bits(columns.numbers(doc), |number: Num| {
            any(&|test| passes(number, test) || *test == Test::Exists)
        });
        let flags = bits(columns.bools(doc), |flag| {
            any(&|test| matches!(test, Test::Exists) || *test == Test::Bool(flag))
        });
        let ords = columns.text.iter().flat_map(|column| column.term_ords(doc));
        let texts = bits(ords, |ord| {
            any(&|test| match test {
                Test::OrdsFrom(ords) => ords.contains(&ord),
                Test::Ords(ords) => ords.contains(ord),
                test => *test == Test::Exists,
            })
        });
        numbers | flags | texts
    }
}

fn bits<T>(values: impl Iterator<Item = T>, test: impl Fn(T) -> bool) -> u64 {
    let values = values.take(64).enumerate();
    values.fold(0, |bits, (place, value)| {
        bits | u64::from(test(value)) << place
    })
}

impl Columns {
    /// How many values `doc` has.
    #[must_use]
    pub fn count(&self, doc: DocId) -> usize {
        let texts = self.text.iter().flat_map(|column| column.term_ords(doc));
        self.numbers(doc).count() + self.bools(doc).count() + texts.count()
    }

    /// Whether all values are in one column, in the order they were written in.
    #[must_use]
    pub fn is_one(&self) -> bool {
        self.numbers.len() + self.bools.len() + usize::from(self.text.is_some()) <= 1
    }
}
