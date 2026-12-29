use rstest::rstest;
use tantivy::{
    DocSet, Index, IndexWriter, SegmentReader, TantivyDocument, Term,
    query::Scorer,
    schema::{Field, IndexRecordOption, Schema, TEXT},
};

use super::*;
use crate::search::bm25::tests::norm_cache;
use crate::search::bm25::{Clause, places::Place, scorer::TextScorer};

/// Word, weight: `a` and `b` in most documents (common), `c` in an eleventh of them.
const WORDS: [(&str, f32); 3] = [("a", 1.3), ("b", 2.1), ("c", 4.0)];

/// One segment where document `d` holds `a`, `b` and `c` varying numbers of times.
fn segment() -> (Index, Field) {
    let mut schema = Schema::builder();
    let field = schema.add_text_field("t", TEXT);
    let index = Index::create_in_ram(schema.build());
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 50_000_000).unwrap();
    for d in 0..40_000_u32 {
        let a = if d % 3 == 0 { 0 } else { 1 + (d * 7919) % 13 };
        let b = if d % 5 == 0 { 0 } else { 1 + (d * 104_729) % 7 };
        let c = if d % 11 == 0 { 1 + (d * 31) % 3 } else { 0 };
        let mut words = Vec::new();
        for (word, times) in [("a", a), ("b", b), ("c", c)] {
            words.extend(std::iter::repeat_n(word, usize::try_from(times).unwrap()));
        }
        let mut doc = TantivyDocument::new();
        doc.add_text(field, format!("z {}", words.join(" ")));
        writer.add_document(doc).unwrap();
    }
    writer.commit().unwrap();
    (index, field)
}

fn docs(reader: &SegmentReader, field: Field) -> Vec<ClauseDocs> {
    let inverted = reader.inverted_index(field).unwrap();
    WORDS
        .iter()
        .map(|&(word, weight)| {
            let term = Term::from_field_text(field, word);
            let postings = inverted
                .read_postings(&term, IndexRecordOption::WithFreqs)
                .unwrap()
                .unwrap();
            let clause = Clause {
                others: Vec::new(),
                terms: vec![(term, 0)],
                boost: 1.0,
                idf: weight,
                held: Vec::new(),
                slop: 0,
            };
            ClauseDocs::new(vec![Place::new([postings]).unwrap()], clause, weight, None)
        })
        .collect()
}

/// The documents of the common words, `a` and `b`, as bit sets; none for `c`.
fn common(reader: &SegmentReader, field: Field) -> Vec<Option<Docs>> {
    let inverted = reader.inverted_index(field).unwrap();
    WORDS
        .iter()
        .map(|&(word, _)| {
            if word == "c" {
                return None;
            }
            let term = Term::from_field_text(field, word);
            let mut postings = inverted
                .read_postings(&term, IndexRecordOption::Basic)
                .unwrap()
                .unwrap();
            let mut set = Docs::with_max(reader.max_doc());
            while postings.doc() != TERMINATED {
                set.insert(postings.doc());
                postings.advance();
            }
            Some(set)
        })
        .collect()
}

/// Every (score, doc) the scorer that reads every match gives, when all three terms must match.
fn every(reader: &SegmentReader, field: Field, cache: &[f32; 256]) -> Vec<(f32, DocId)> {
    let mut scorer = TextScorer::new(docs(reader, field), WORDS.len(), None, cache);
    let mut every = Vec::new();
    while scorer.doc() != TERMINATED {
        every.push((scorer.score(), scorer.doc()));
        scorer.advance();
    }
    every
}

/// The best `keep` (score, doc) pairs, best first, earlier documents first on ties.
fn best(mut hits: Vec<(f32, DocId)>, keep: usize) -> Vec<(f32, DocId)> {
    hits.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.truncate(keep);
    hits
}

#[test]
fn skipping_keeps_the_same_best_hits() {
    let (index, field) = segment();
    let searcher = index.reader().unwrap().searcher();
    let reader = searcher.segment_reader(0);
    let cache = norm_cache(3);
    let every = every(reader, field, &cache);
    let mut hits: Vec<(f32, DocId)> = Vec::new();
    run(
        docs(reader, field),
        2,
        &common(reader, field),
        None,
        &cache,
        f32::NEG_INFINITY,
        &mut |doc, score| {
            hits.push((score, doc));
            hits = best(std::mem::take(&mut hits), 10);
            if hits.len() == 10 {
                hits[9].0
            } else {
                f32::NEG_INFINITY
            }
        },
    );
    assert_eq!(hits, best(every, 10));
}

#[test]
fn without_a_threshold_every_match_is_passed_in_order() {
    let (index, field) = segment();
    let searcher = index.reader().unwrap().searcher();
    let reader = searcher.segment_reader(0);
    let cache = norm_cache(3);
    let mut passed = Vec::new();
    run(
        docs(reader, field),
        2,
        &common(reader, field),
        None,
        &cache,
        f32::NEG_INFINITY,
        &mut |doc, score| {
            passed.push((score, doc));
            f32::NEG_INFINITY
        },
    );
    assert_eq!(passed, every(reader, field, &cache));
}

#[rstest]
#[case::common("a", 40_000, Some(26_666))]
#[case::rare("c", 40_000, None)]
#[case::the_lead_is_rarer("a", 832, None)]
#[case::the_lead_is_just_common_enough("a", 833, Some(26_666))]
fn a_common_word_is_read_whole(
    #[case] word: &str,
    #[case] lead: u32,
    #[case] expected: Option<usize>,
) {
    let (index, field) = segment();
    let searcher = index.reader().unwrap().searcher();
    let reader = searcher.segment_reader(0);
    let inverted = reader.inverted_index(field).unwrap();
    let term = Term::from_field_text(field, word);
    let info = inverted.get_term_info(&term).unwrap().unwrap();
    let found = Docs::common(&inverted, &info, reader.max_doc(), lead).unwrap();
    let count = found.map(|docs| {
        (0..reader.max_doc())
            .filter(|&doc| docs.contains(doc))
            .count()
    });
    assert_eq!(count, expected);
}
