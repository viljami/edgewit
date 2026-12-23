use std::{collections::BTreeSet, net::TcpListener};

use super::free_port;

#[test]
fn ports_are_free_differ_and_are_not_the_kernels() {
    let ports: BTreeSet<u16> = (0..200).map(|_| free_port()).collect();
    assert_eq!(ports.len(), 200);
    assert!(ports.iter().all(|port| (20_000..32_000).contains(port)));
    let last = ports.last().expect("a port");
    TcpListener::bind(("127.0.0.1", *last)).expect("a free port");
}

#[test]
fn a_port_in_use_is_passed_over() {
    let before = free_port();
    let taken: Vec<TcpListener> = (before + 1..before + 50)
        .filter_map(|port| TcpListener::bind(("127.0.0.1", port)).ok())
        .collect();
    let port = free_port();
    let used = |held: &TcpListener| held.local_addr().expect("an address").port() == port;
    assert!(!taken.iter().any(used), "{port}");
}
