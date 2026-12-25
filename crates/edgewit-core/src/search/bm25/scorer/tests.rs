use tantivy::{
    Index, IndexWriter, TantivyDocument, Term,
    schema::{Field, IndexRecordOption, Schema, TEXT},
};

use super::*;

/// Document `d` of `texts` is `texts[d]`, in one segment of a whitespace-tokenized text field.
fn segment(texts: &[&str]) -> (Index, Field) {
    let mut schema = Schema::builder();
    let field = schema.add_text_field("t", TEXT);
    let index = Index::create_in_ram(schema.build());
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 15_000_000).unwrap();
    for text in texts {
        let mut doc = TantivyDocument::new();
        doc.add_text(field, text);
        writer.add_document(doc).unwrap();
    }
    writer.commit().unwrap();
    (index, field)
}

/// A clause for `words` (a phrase when several), weighted 1.
fn clause(index: &Index, field: Field, words: &[&str], slop: u32) -> ClauseDocs {
    let searcher = index.reader().unwrap().searcher();
    let inverted = searcher.segment_reader(0).inverted_index(field).unwrap();
    let option = if words.len() > 1 {
        IndexRecordOption::WithFreqsAndPositions
    } else {
        IndexRecordOption::WithFreqs
    };
    let terms: Vec<(Term, u32)> = words
        .iter()
        .zip(0..)
        .map(|(word, offset)| (Term::from_field_text(field, word), offset))
        .collect();
    let postings: Option<Vec<_>> = terms
        .iter()
        .map(|(term, _)| Place::new(inverted.read_postings(term, option).unwrap()))
        .collect();
    let clause = Clause {
        others: Vec::new(),
        terms,
        boost: 1.0,
        idf: 1.0,
        held: Vec::new(),
        slop,
    };
    ClauseDocs::new(postings.unwrap_or_default(), clause, 1.0, None)
}

fn docs(mut scorer: TextScorer) -> Vec<DocId> {
    let mut found = Vec::new();
    while scorer.doc() != TERMINATED {
        found.push(scorer.doc());
        scorer.advance();
    }
    found
}

const TEXTS: [&str; 6] = ["a b", "b", "a", "c a b", "b a", "a a b"];

#[test]
fn any_clause_matches_by_default() {
    let (index, field) = segment(&TEXTS);
    let clauses = vec![
        clause(&index, field, &["a"], 0),
        clause(&index, field, &["c"], 0),
    ];
    assert_eq!(
        docs(TextScorer::new(clauses, 1, None, &[1.0; 256])),
        vec![0, 2, 3, 4, 5]
    );
}

#[test]
fn every_clause_must_match_when_the_minimum_says_so() {
    let (index, field) = segment(&TEXTS);
    let clauses = vec![
        clause(&index, field, &["a"], 0),
        clause(&index, field, &["b"], 0),
    ];
    assert_eq!(
        docs(TextScorer::new(clauses, 2, None, &[1.0; 256])),
        vec![0, 3, 4, 5]
    );
}

#[test]
fn a_missing_term_matches_nothing_but_leaves_the_other_clauses() {
    let (index, field) = segment(&TEXTS);
    let any = vec![
        clause(&index, field, &["zzz"], 0),
        clause(&index, field, &["c"], 0),
    ];
    assert_eq!(docs(TextScorer::new(any, 1, None, &[1.0; 256])), vec![3]);
    let all = vec![
        clause(&index, field, &["zzz"], 0),
        clause(&index, field, &["c"], 0),
    ];
    assert!(docs(TextScorer::new(all, 2, None, &[1.0; 256])).is_empty());
}

#[test]
fn phrases_need_their_terms_in_order() {
    let (index, field) = segment(&TEXTS);
    let phrase = vec![clause(&index, field, &["a", "b"], 0)];
    assert_eq!(
        docs(TextScorer::new(phrase, 1, None, &[1.0; 256])),
        vec![0, 3, 5]
    );
}

#[test]
fn scores_add_up_the_matching_clauses() {
    let (index, field) = segment(&TEXTS);
    let clauses = vec![
        clause(&index, field, &["a"], 0),
        clause(&index, field, &["b"], 0),
    ];
    let mut scorer = TextScorer::new(clauses, 1, None, &[1.0; 256]);
    // Weight 1, norm 1: a clause scores 1 - 1 / (1 + freq).
    assert_eq!(scorer.seek(1), 1);
    assert_eq!(scorer.score().to_bits(), 0.5_f32.to_bits());
    assert_eq!(scorer.seek(5), 5);
    let expected = f32_of(f64::from(1.0_f32 - 1.0 / 3.0) + f64::from(0.5_f32));
    assert_eq!(scorer.score().to_bits(), expected.to_bits());
}
