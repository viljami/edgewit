use super::*;

#[test]
fn a_message_of_kafka_says_what_comes_after_it() {
    let record = Record::from(edgewit_kafka::Record {
        offset: 7,
        timestamp: 1000,
        value: None,
    });
    assert_eq!(record.number, "7");
    assert_eq!(record.next, Next::Offset(8));
}
