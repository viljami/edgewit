use super::*;

#[test]
fn each_place_is_gone_to_once() {
    let mut resumed = Resumed::default();
    assert!(resumed.is_never());
    resumed.again(&BTreeMap::from([(1, Start::Offset("5".to_owned()))]));
    resumed.again(&BTreeMap::new());

    assert!(!resumed.is_never());
    assert_eq!(resumed.times, 2);
    assert_eq!(
        resumed.place(1, 0),
        Some((1, Start::Offset("5".to_owned())))
    );
    assert_eq!(resumed.place(1, 1), None);
    assert_eq!(resumed.place(0, 0), None);

    resumed.again(&BTreeMap::from([(1, Start::Time(7))]));
    assert_eq!(resumed.place(1, 1), Some((3, Start::Time(7))));
}
