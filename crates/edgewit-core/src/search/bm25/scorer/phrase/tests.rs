use rstest::rstest;
use tantivy::{
    DocSet, Index, IndexWriter, TantivyDocument, Term,
    query::Scorer,
    schema::{IndexRecordOption, Schema, TEXT},
};

use super::*;
use crate::search::bm25::{Clause, places::Place, scorer::TextScorer, tests::norm_cache};

/// Hits as (score, document), best first.
type Hits = Vec<(f32, DocId)>;

/// The phrase `x y`'s best `keep` hits, best first, from every match scored and from [`run`], and how many
/// documents [`run`] passed on. Document `d` holds the phrase up to 7 times, sometimes the words apart or the
/// other way round, and sometimes one more `y` on its own.
fn both_ways(keep: usize) -> (Hits, Hits, usize) {
    let mut schema = Schema::builder();
    let field = schema.add_text_field("t", TEXT);
    let index = Index::create_in_ram(schema.build());
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 50_000_000).unwrap();
    for d in 0..5_000_u32 {
        let times = usize::try_from((d * 7919) % 8).unwrap();
        let mut text = vec!["x y"; times].join(" z ");
        match d % 4 {
            0 => text.push_str(" y z x"),
            1 => text.push_str(" x z y"),
            2 => text.push_str(" y"),
            _ => {}
        }
        let mut doc = TantivyDocument::new();
        doc.add_text(field, text);
        writer.add_document(doc).unwrap();
    }
    writer.commit().unwrap();
    let searcher = index.reader().unwrap().searcher();
    let reader = searcher.segment_reader(0);
    let inverted = reader.inverted_index(field).unwrap();
    let docs = || {
        let terms: Vec<(Term, u32)> = vec![
            (Term::from_field_text(field, "x"), 0),
            (Term::from_field_text(field, "y"), 1),
        ];
        let postings = terms
            .iter()
            .map(|(term, _)| {
                let found = inverted.read_postings(term, IndexRecordOption::WithFreqsAndPositions);
                Place::new(found.unwrap()).unwrap()
            })
            .collect();
        let clause = Clause {
            others: Vec::new(),
            terms,
            boost: 1.0,
            idf: 2.0,
            held: Vec::new(),
            slop: 0,
        };
        ClauseDocs::new(postings, clause, 2.0, None)
    };
    let cache = norm_cache(3);
    let mut scorer = TextScorer::new(vec![docs()], 1, None, &cache);
    let mut every = Vec::new();
    while scorer.doc() != TERMINATED {
        every.push((scorer.score(), scorer.doc()));
        scorer.advance();
    }
    let mut hits = Vec::new();
    let mut called = 0;
    run(
        docs(),
        None,
        &cache,
        f32::NEG_INFINITY,
        &mut |doc, score| {
            called += 1;
            hits.push((score, doc));
            hits = best(std::mem::take(&mut hits), keep);
            if hits.len() == keep {
                hits[keep - 1].0
            } else {
                f32::NEG_INFINITY
            }
        },
    );
    (best(every, keep), hits, called)
}

fn best(mut hits: Hits, keep: usize) -> Hits {
    hits.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.truncate(keep);
    hits
}

#[rstest]
#[case::few(10)]
#[case::many(900)]
fn passing_over_documents_keeps_the_same_best_hits(#[case] keep: usize) {
    let (expected, hits, called) = both_ways(keep);
    assert_eq!(hits, expected);
    assert!(called < keep * 3, "{called}");
}

#[test]
fn without_a_threshold_every_match_is_passed() {
    let (expected, hits, called) = both_ways(5_000);
    assert_eq!(hits, expected);
    assert_eq!(called, expected.len());
}
