use rstest::rstest;

use super::{cleartext_warning, exposure_warning, transport_warning};

#[rstest]
#[case::off_reachable(false, "0.0.0.0:9200", true)]
#[case::off_loopback(false, "127.0.0.1:9200", false)]
#[case::on(true, "0.0.0.0:9200", false)]
fn security_off_on_a_reachable_address_warns(
    #[case] enabled: bool,
    #[case] bind: &str,
    #[case] warns: bool,
) {
    let warning = exposure_warning(enabled, bind.parse().expect("socket address"));

    assert_eq!(warning.is_some(), warns, "{warning:?}");
}

#[rstest]
#[case::reachable(false, "0.0.0.0:9200", true)]
#[case::https(true, "0.0.0.0:9200", false)]
#[case::loopback(false, "127.0.0.1:9200", false)]
fn passwords_over_cleartext_on_a_reachable_address_warn(
    #[case] tls: bool,
    #[case] bind: &str,
    #[case] warns: bool,
) {
    let warning = cleartext_warning(bind.parse().expect("socket address"), tls);

    assert_eq!(warning.is_some(), warns, "{warning:?}");
}

#[rstest]
#[case::reachable("0.0.0.0:9300", false, true)]
#[case::mutual_tls("0.0.0.0:9300", true, false)]
#[case::loopback("127.0.0.1:9300", false, false)]
fn a_transport_without_mutual_tls_on_a_reachable_address_warns(
    #[case] transport: &str,
    #[case] mutual_tls: bool,
    #[case] warns: bool,
) {
    let warning = transport_warning(transport.parse().expect("socket address"), mutual_tls);

    assert_eq!(
        warning.as_deref(),
        warns.then_some(
            "transport.tls is off and the transport on 0.0.0.0:9300 is not a loopback address: anyone who can reach \
             it can join the cluster as a node and read or change every index; set transport.tls.cert_file, \
             transport.tls.key_file and transport.tls.ca_file"
        )
    );
}
