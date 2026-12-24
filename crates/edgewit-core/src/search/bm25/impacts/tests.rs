use tantivy::{
    Index, IndexWriter, TantivyDocument,
    schema::{Schema, TEXT},
};

use super::*;
use crate::search::bm25::tests::norm_cache;

/// One segment of `docs` documents; document `d` holds the word `a` `1 + (d * 7919) % 13` times, every third none.
fn segment(docs: u32) -> (Index, Term) {
    let mut schema = Schema::builder();
    let field = schema.add_text_field("t", TEXT);
    let index = Index::create_in_ram(schema.build());
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 50_000_000).unwrap();
    for d in 0..docs {
        let mut doc = TantivyDocument::new();
        let times = if d % 3 == 0 { 0 } else { 1 + (d * 7919) % 13 };
        let text = vec!["a"; usize::try_from(times).unwrap()].join(" ");
        doc.add_text(field, format!("b {text}"));
        writer.add_document(doc).unwrap();
    }
    writer.commit().unwrap();
    (index, Term::from_field_text(field, "a"))
}

#[test]
fn blocks_bound_every_posting_they_cover() {
    let (index, term) = segment(10_000);
    let searcher = index.reader().unwrap().searcher();
    let reader = searcher.segment_reader(0);
    let blocks = blocks(reader, &term, None).unwrap().unwrap();
    let mut postings = reader
        .inverted_index(term.field())
        .unwrap()
        .read_postings(&term, IndexRecordOption::WithFreqs)
        .unwrap()
        .unwrap();
    let mut block = blocks.iter();
    let mut current = block.next().unwrap();
    let mut doc = postings.doc();
    while doc != TERMINATED {
        if doc > current.last {
            current = block.next().unwrap();
        }
        assert!(postings.term_freq() <= current.max_freq, "doc {doc}");
        doc = postings.advance();
    }
    assert!(block.next().is_none());
}

#[test]
fn rare_terms_have_no_blocks() {
    let (index, term) = segment(100);
    let searcher = index.reader().unwrap().searcher();
    assert!(
        blocks(searcher.segment_reader(0), &term, None)
            .unwrap()
            .is_none()
    );
}

/// The best `keep` (score, doc) pairs, best first, earlier documents first on ties.
fn best(mut hits: Vec<(f32, DocId)>, keep: usize) -> Vec<(f32, DocId)> {
    hits.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.truncate(keep);
    hits
}

#[test]
fn pruning_keeps_the_same_best_hits() {
    let (index, term) = segment(20_000);
    let searcher = index.reader().unwrap().searcher();
    let reader = searcher.segment_reader(0);
    let blocks = blocks(reader, &term, None).unwrap().unwrap();
    let cache = norm_cache(3);
    let scoring = Scoring {
        weight: 1.7,
        norms: None,
        cache: &cache,
    };
    let run = |threshold_from_hits: bool| {
        let mut hits: Vec<(f32, DocId)> = Vec::new();
        let mut called = 0;
        prune(
            reader,
            &term,
            &blocks,
            &scoring,
            f32::NEG_INFINITY,
            &mut |doc, score| {
                called += 1;
                hits.push((score, doc));
                hits = best(std::mem::take(&mut hits), 5);
                if threshold_from_hits && hits.len() == 5 {
                    hits[4].0
                } else {
                    f32::NEG_INFINITY
                }
            },
        )
        .unwrap();
        (hits, called)
    };
    let (all, every) = run(false);
    let (pruned, fewer) = run(true);
    assert_eq!(pruned, all);
    assert!(fewer < every, "{fewer} of {every}");
}
