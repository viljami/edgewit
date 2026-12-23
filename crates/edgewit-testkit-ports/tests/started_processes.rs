//! In a process of its own, because the other tests listen on ports.

use std::{
    net::TcpStream,
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

use edgewit_testkit_ports::free_port;

/// Else a test that asks its server for an answer before the server listens gets a connection that is then reset.
#[test]
fn no_process_that_starts_meanwhile_listens_on_a_free_port() {
    let done = AtomicBool::new(false);
    let answered = thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    Command::new("true").status().expect("run a program");
                }
            });
        }
        let answered = (0..6000)
            .map(|_| free_port())
            .filter(|&port| TcpStream::connect(("127.0.0.1", port)).is_ok())
            .count();
        done.store(true, Ordering::Relaxed);
        answered
    });
    assert_eq!(answered, 0);
}
