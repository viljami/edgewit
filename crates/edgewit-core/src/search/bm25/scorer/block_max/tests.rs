use rstest::rstest;
use tantivy::{
    DocSet, Index, IndexWriter, SegmentReader, TantivyDocument, Term,
    query::Scorer,
    schema::{Field, IndexRecordOption, Schema, TEXT},
};

use super::*;
use crate::search::bm25::{Clause, impacts, places::Place, scorer::TextScorer, tests::norm_cache};

/// Word, weight: `a` and `b` in thousands of documents (with blocks), `c` in few (bounded by its weight).
const WORDS: [(&str, f32); 3] = [("a", 1.3), ("b", 2.1), ("c", 4.0)];

/// One segment where document `d` holds `a`, `b` and `c` varying numbers of times.
fn segment() -> (Index, Field) {
    let mut schema = Schema::builder();
    let field = schema.add_text_field("t", TEXT);
    let index = Index::create_in_ram(schema.build());
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 50_000_000).unwrap();
    for d in 0..20_000_u32 {
        let a = if d % 3 == 0 { 0 } else { 1 + (d * 7919) % 13 };
        let b = if d % 5 == 0 { 0 } else { 1 + (d * 104_729) % 7 };
        let c = u32::from(d % 97 == 0);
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

fn clauses(reader: &SegmentReader, field: Field, count: usize) -> Vec<Bounded> {
    let inverted = reader.inverted_index(field).unwrap();
    WORDS[..count]
        .iter()
        .map(|&(word, weight)| {
            let term = Term::from_field_text(field, word);
            let postings = inverted
                .read_postings(&term, IndexRecordOption::WithFreqs)
                .unwrap()
                .unwrap();
            let blocks = impacts::blocks(reader, &term, None)
                .unwrap()
                .into_iter()
                .collect();
            let clause = Clause {
                others: Vec::new(),
                terms: vec![(term, 0)],
                boost: 1.0,
                idf: weight,
                held: Vec::new(),
                slop: 0,
            };
            Bounded {
                docs: ClauseDocs::new(vec![Place::new([postings]).unwrap()], clause, weight, None),
                blocks,
            }
        })
        .collect()
}

/// The best `keep` (score, doc) pairs, best first, earlier documents first on ties.
fn best(mut hits: Vec<(f32, DocId)>, keep: usize) -> Vec<(f32, DocId)> {
    hits.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.truncate(keep);
    hits
}

#[rstest]
#[case::two(2)]
#[case::three(3)]
fn skipping_keeps_the_same_best_hits(#[case] count: usize) {
    let (index, field) = segment();
    let searcher = index.reader().unwrap().searcher();
    let reader = searcher.segment_reader(0);
    let cache = norm_cache(3);
    let docs = clauses(reader, field, count)
        .into_iter()
        .map(|clause| clause.docs)
        .collect();
    let mut scorer = TextScorer::new(docs, 1, None, &cache);
    let mut every = Vec::new();
    while scorer.doc() != TERMINATED {
        every.push((scorer.score(), scorer.doc()));
        scorer.advance();
    }
    let mut hits: Vec<(f32, DocId)> = Vec::new();
    let mut called = 0;
    run(
        clauses(reader, field, count),
        None,
        &cache,
        f32::NEG_INFINITY,
        &mut |doc, score| {
            called += 1;
            hits.push((score, doc));
            hits = best(std::mem::take(&mut hits), 10);
            if hits.len() == 10 {
                hits[9].0
            } else {
                f32::NEG_INFINITY
            }
        },
    );
    assert_eq!(hits, best(every.clone(), 10));
    assert!(called < every.len() / 2, "{called} of {}", every.len());
}

#[test]
fn without_a_threshold_every_match_is_passed() {
    let (index, field) = segment();
    let searcher = index.reader().unwrap().searcher();
    let reader = searcher.segment_reader(0);
    let cache = norm_cache(3);
    let docs = clauses(reader, field, 3)
        .into_iter()
        .map(|clause| clause.docs)
        .collect();
    let mut scorer = TextScorer::new(docs, 1, None, &cache);
    let mut every = Vec::new();
    while scorer.doc() != TERMINATED {
        every.push((scorer.doc(), scorer.score()));
        scorer.advance();
    }
    let mut passed = Vec::new();
    run(
        clauses(reader, field, 3),
        None,
        &cache,
        f32::NEG_INFINITY,
        &mut |doc, score| {
            passed.push((doc, score));
            f32::NEG_INFINITY
        },
    );
    assert_eq!(passed, every);
}

/// One segment where document `d` holds the phrase `x y` up to 9 times in its first thousand documents and up to 5
/// times after, and every other document one more `x` on its own.
fn phrases() -> (Index, Field) {
    let mut schema = Schema::builder();
    let field = schema.add_text_field("t", TEXT);
    let index = Index::create_in_ram(schema.build());
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 50_000_000).unwrap();
    for d in 0..20_000_u32 {
        let times = if d < 1_000 { 1 + d % 9 } else { 1 + d % 5 };
        let mut text = vec!["x y"; usize::try_from(times).unwrap()].join(" z ");
        if d % 2 == 0 {
            text.push_str(" z x");
        }
        let mut doc = TantivyDocument::new();
        doc.add_text(field, text);
        writer.add_document(doc).unwrap();
    }
    writer.commit().unwrap();
    (index, field)
}

fn phrase(reader: &SegmentReader, field: Field) -> Bounded {
    let inverted = reader.inverted_index(field).unwrap();
    let terms: Vec<(Term, u32)> = ["x", "y"]
        .into_iter()
        .zip(0..)
        .map(|(word, offset)| (Term::from_field_text(field, word), offset))
        .collect();
    let postings = terms
        .iter()
        .map(|(term, _)| {
            let found = inverted.read_postings(term, IndexRecordOption::WithFreqsAndPositions);
            Place::new(found.unwrap()).unwrap()
        })
        .collect();
    let blocks = terms
        .iter()
        .filter_map(|(term, _)| impacts::blocks(reader, term, None).unwrap())
        .collect();
    let clause = Clause {
        others: Vec::new(),
        terms,
        boost: 1.0,
        idf: 2.5,
        held: Vec::new(),
        slop: 0,
    };
    Bounded {
        docs: ClauseDocs::new(postings, clause, 2.5, None),
        blocks,
    }
}

#[test]
fn a_phrase_skips_by_its_terms_bounds() {
    let (index, field) = phrases();
    let searcher = index.reader().unwrap().searcher();
    let reader = searcher.segment_reader(0);
    let cache = norm_cache(3);
    let mut scorer = TextScorer::new(vec![phrase(reader, field).docs], 1, None, &cache);
    let mut every = Vec::new();
    while scorer.doc() != TERMINATED {
        every.push((scorer.score(), scorer.doc()));
        scorer.advance();
    }
    let mut hits: Vec<(f32, DocId)> = Vec::new();
    let mut called = 0;
    run(
        vec![phrase(reader, field)],
        None,
        &cache,
        f32::NEG_INFINITY,
        &mut |doc, score| {
            called += 1;
            hits.push((score, doc));
            hits = best(std::mem::take(&mut hits), 10);
            if hits.len() == 10 {
                hits[9].0
            } else {
                f32::NEG_INFINITY
            }
        },
    );
    assert_eq!(hits, best(every.clone(), 10));
    assert!(called < every.len() / 10, "{called} of {}", every.len());
}

#[rstest]
#[case::one(vec![vec![(5, 1.0), (9, 3.0)]], vec![(5, 1.0), (9, 3.0)])]
#[case::two(
    vec![vec![(5, 1.0), (9, 3.0)], vec![(3, 2.0), (7, 0.5), (12, 4.0)]],
    vec![(3, 1.0), (5, 0.5), (7, 0.5), (9, 3.0)],
)]
#[case::none(vec![], vec![])]
fn the_tightest_bound_of_each_stretch(
    #[case] lists: Vec<Vec<(DocId, f32)>>,
    #[case] merged: Vec<(DocId, f32)>,
) {
    assert_eq!(tightest(lists), merged);
}
