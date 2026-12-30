use rstest::rstest;
use tokio::net::TcpListener;

use super::*;

#[rstest]
#[case::longest(LONGEST, "the connection to the broker failed: unexpected end of file")]
#[case::longer(LONGEST + 1, "the connection to the broker failed: the answer is too long")]
#[tokio::test]
async fn refuses_an_answer_that_is_too_long(#[case] length: u32, #[case] expected: &str) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let answer = async {
        let (mut stream, _) = listener.accept().await.unwrap();
        // It reads the request first, so that the end of the connection does not take the answer with it.
        let asked = stream.read_u32().await.unwrap();
        let mut request = vec![0; usize::try_from(asked).unwrap()];
        stream.read_exact(&mut request).await.unwrap();
        stream.write_u32(length).await.unwrap();
    };

    let security = Security::default();
    let connector = Connector::new("reader", &security).unwrap();
    let (opened, ()) = tokio::join!(connector.open("127.0.0.1", port), answer);

    let expected = format!("cannot connect to 127.0.0.1:{port}: {expected}");
    assert_eq!(opened.unwrap_err().to_string(), expected);
}
