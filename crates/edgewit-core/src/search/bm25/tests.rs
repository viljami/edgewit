use rstest::rstest;

use super::*;
use crate::similarity::{Similarities, Similarity};

#[rstest]
#[case::zero(0, 0)]
#[case::exact_below_free_values(23, 23)]
#[case::first_encoded(24, 24)]
#[case::rounded_down(100, 57)]
#[case::negative(-5, 0)]
#[case::huge(i64::MAX, 255)]
fn lengths_encode_as_lucene_small_float(#[case] length: i64, #[case] byte: u8) {
    assert_eq!(int_to_byte4(length), byte);
}

#[rstest]
#[case::exact(23, 23)]
#[case::rounded(57, 96)]
fn bytes_decode_to_the_lower_bound_of_their_lengths(#[case] byte: u8, #[case] length: u32) {
    assert_eq!(byte4_to_int(byte), length);
}

#[test]
fn every_byte_round_trips() {
    for byte in 0..=u8::MAX {
        let length = i64::from(byte4_to_int(byte));
        assert_eq!(int_to_byte4(length), byte, "{byte}");
    }
}

#[rstest]
#[case::exact(0.5, 0.5)]
#[case::rounds_to_nearest(0.1, 0.1)]
#[case::halfway_rounds_to_even(1.0 + f64::from(f32::EPSILON) / 2.0, 1.0)]
#[case::above_halfway_rounds_up(1.0 + f64::from(f32::EPSILON) * 0.75, 1.0 + f32::EPSILON)]
fn f32_of_is_the_nearest_float(#[case] value: f64, #[case] expected: f32) {
    assert_eq!(f32_of(value).to_bits(), expected.to_bits());
}

#[test]
fn idf_is_lucenes() {
    let stats = Stats {
        doc_count: 10,
        sum_total_term_freq: 40,
        sum_doc_freq: 4,
        ..Stats::default()
    };
    // ln(1 + (10 - 1 + 0.5) / (1 + 0.5))
    assert_eq!(stats.idf(1).to_bits(), 1.992_430_2_f32.to_bits());
    assert_eq!(stats.avgdl().to_bits(), 4.0_f32.to_bits());
    let phrase = f64::from(stats.idf(1)) + f64::from(stats.idf(3));
    assert_eq!(
        stats.phrase_idf(&[Held::once(1), Held::once(3)]).to_bits(),
        f32_of(phrase).to_bits()
    );
    assert_eq!(stats.phrase_idf(&[]).to_bits(), 0.0_f32.to_bits());
}

/// The cache for texts of `average` words.
pub(super) fn norm_cache(average: u32) -> [f32; 256] {
    weighed(average, Weighing::default()).norm_cache()
}

fn weighed(average: u32, weighing: Weighing) -> Stats {
    Stats {
        doc_count: 1,
        sum_total_term_freq: average.into(),
        sum_doc_freq: 4,
        weighing,
    }
}

/// Without lengths every text weighs as one of a single word does.
#[test]
fn any_length_weighs_as_one_word() {
    let cache = weighed(4, Similarity::default().weighing(false)).norm_cache();
    let one = norm_cache(4)[1].to_bits();
    assert!(cache.iter().all(|weight| weight.to_bits() == one));
}

/// Neither how often a word occurs, nor how rare it is, nor the length counts.
#[test]
fn the_boost_alone_weighs() {
    let boolean = Similarities::default().get(Some("boolean")).unwrap();
    let stats = weighed(4, boolean.weighing(true));
    assert!(stats.norm_cache().iter().all(|weight| weight.is_infinite()));
    assert_eq!(stats.idf(1).to_bits(), 1.0_f32.to_bits());
    assert_eq!(
        stats.phrase_idf(&[Held::once(1); 2]).to_bits(),
        1.0_f32.to_bits()
    );
}

#[test]
fn norm_cache_scales_by_length_over_average() {
    let cache = norm_cache(4);
    // A document of average length: 1 / k1.
    assert!((cache[4] - 1.0 / 1.2).abs() < f32::EPSILON);
    assert!(cache[2] > cache[4] && cache[4] > cache[8]);
}

#[rstest]
#[case::to_a_match(5, 5, 2.0)]
#[case::between_matches(6, 9, 3.0)]
#[case::past_the_end(10, TERMINATED, 0.0)]
fn scored_seeks_to_the_first_document_at_or_after_the_target(
    #[case] target: DocId,
    #[case] doc: DocId,
    #[case] score: Score,
) {
    let mut scored = Scored::new(vec![(1, 1.0), (5, 2.0), (9, 3.0)]);
    assert_eq!(scored.seek(target), doc);
    assert_eq!(scored.doc(), doc);
    assert!((scored.score() - score).abs() < f32::EPSILON);
}

#[test]
fn scored_keeps_its_place_after_a_seek() {
    let mut scored = Scored::new(vec![(1, 1.0), (5, 2.0), (9, 3.0)]);
    scored.seek(5);
    assert_eq!(scored.advance(), 9);
    assert_eq!(scored.advance(), TERMINATED);
}
