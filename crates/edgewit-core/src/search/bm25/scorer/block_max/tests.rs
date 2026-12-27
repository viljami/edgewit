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
    (0..count)
        .map(|at| {
            let (word, weight) = WORDS[at % WORDS.len()];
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
#[case::many(20)]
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
        reader.max_doc(),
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

#[rstest]
#[case::bounded_by_blocks(true)]
#[case::bounded_by_weights(false)]
fn without_a_threshold_every_match_is_passed(#[case] by_blocks: bool) {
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
    let mut clauses = clauses(reader, field, 3);
    if !by_blocks {
        for clause in &mut clauses {
            clause.blocks.clear();
        }
    }
    run(
        clauses,
        reader.max_doc(),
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

#[test]
fn a_bound_is_that_of_the_blocks_a_window_reaches() {
    let mut docs = ClauseDocs::new(Vec::new(), Clause::default(), 9.0, None);
    docs.doc = 0;
    let mut lane = Lane {
        docs,
        bounds: vec![(10, 1.0), (20, 3.0), (30, 2.0)],
        at: 0,
        max: 0.0,
    };
    // The start of a window, the end of its block, and the bounds up to documents 10, 11 and 30.
    for (start, end, bounds) in [
        (0, Some(10), [1.0, 3.0, 3.0]),
        (10, Some(10), [1.0, 3.0, 3.0]),
        (11, Some(20), [3.0, 3.0, 3.0]),
        (21, Some(30), [2.0, 2.0, 2.0]),
        (31, None, [0.0, 0.0, 0.0]),
    ] {
        assert_eq!(lane.block_end(start), end, "from {start}");
        let found = [10, 11, 30].map(|end| lane.bound(end).to_bits());
        assert_eq!(found, bounds.map(f32::to_bits), "from {start}");
    }
    lane.docs.doc = 31;
    assert_eq!(lane.bound(30).to_bits(), 0.0_f32.to_bits());
    lane.bounds.clear();
    assert_eq!(lane.bound(31).to_bits(), 9.0_f32.to_bits());
}

/// Reading on goes a stretch of documents at a time, a seek past it straight to a document: both find the same.
#[rstest]
#[case::one_by_one(2, 1)]
#[case::leaps_within_a_stretch(7, 50)]
#[case::leaps_past_it(3, 5_000)]
fn reading_on_finds_what_seeking_does(#[case] every: u32, #[case] leap: u32) {
    let (index, field) = segment();
    let searcher = index.reader().unwrap().searcher();
    let reader = searcher.segment_reader(0);
    let cache = norm_cache(3);
    let scorer = || {
        let docs = clauses(reader, field, 3).into_iter();
        TextScorer::new(docs.map(|clause| clause.docs).collect(), 1, None, &cache)
    };
    let (mut read, mut sought) = (scorer(), scorer());
    let mut steps = 0;
    while sought.doc() != TERMINATED {
        steps += 1;
        let target = sought.doc() + if steps % every == 0 { leap } else { 1 };
        sought.seek(target);
        if target == read.doc() + 1 {
            read.advance();
        } else {
            read.seek(target);
        }
        assert_eq!(
            (read.doc(), read.score().to_bits()),
            (sought.doc(), sought.score().to_bits())
        );
    }
    assert_eq!(read.advance(), TERMINATED);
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
        reader.max_doc(),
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
