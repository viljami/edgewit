use rstest::rstest;

use super::*;

/// Distances that OpenSearch 3.10.1 shows, to the last digit.
#[rstest]
#[case::the_same_place((45.0, 90.0), (45.0, 90.0), 0.0)]
#[case::a_street_east((45.0, 90.0), (45.0, 90.005_493_164_062_5), 431.909_883_121_206_3)]
#[case::a_street_south((45.0, 90.0), (44.994_506_835_937_5, 90.0), 610.812_814_549_965_3)]
#[case::an_ocean((0.0, 0.0), (22.5, -45.0), 5_471_968.702_494_282)]
#[case::a_quarter((0.0, 0.0), (45.0, 90.0), 10_007_557.176_093_183)]
#[case::over_the_equator((-22.5, 22.5), (45.0, 90.005_493_164_062_5), 10_139_165.559_202_766)]
#[case::farther_than_the_table((45.0, 90.0), (22.5, -45.0), 11_234_160.728_532_037)]
#[case::steep((-22.5, 22.5), (0.0, 179.956_054_687_5), 16_520_302.933_012_597)]
#[case::nearly_the_other_side((0.0, 0.0), (0.0, 179.956_054_687_5), 20_010_227.849_656_656)]
#[case::the_other_side((45.0, 90.0), (-45.0, -90.0), 20_015_114.352_186_374)]
fn a_distance_has_lucenes_last_digit(
    #[case] from: (f64, f64),
    #[case] to: (f64, f64),
    #[case] expected: f64,
) {
    assert_eq!(
        metres(from, to).to_bits(),
        expected.to_bits(),
        "{}",
        metres(from, to)
    );
    assert_eq!(metres(to, from).to_bits(), expected.to_bits(), "back");
}

#[test]
fn the_tables_agree_with_the_library() {
    for at in 0..=2000 {
        let part = f64::from(at) / 2000.0;
        assert!(
            (cos(part * 7.0) - (part * 7.0).cos()).abs() < 1e-14,
            "{part}"
        );
        assert!((asin(part) - part.asin()).abs() < 1e-14, "{part}");
    }
}
