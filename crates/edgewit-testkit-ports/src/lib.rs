//! Ports for the servers that tests start. A test must name the port before its server binds it. A port from `bind(0)`
//! may be gone by then: the kernel gives it to the next connection or listener that asks for any port. The ports here
//! are below those the kernel gives away (from 32768 on Linux, from 49152 on macOS), so only a test can take one.
#![forbid(unsafe_code)]

use std::{
    net::{Ipv4Addr, TcpStream},
    sync::atomic::{AtomicU32, Ordering},
};

const FIRST: u32 = 20_000;
const COUNT: u32 = 12_000;
/// How many ports lie between the first ones of two processes that started one after the other.
const APART: u32 = 60;

/// A port that nothing listens on, and that this process hands out once.
///
/// It asks by connecting. To listen for a moment instead would leave the socket with every process that another test
/// starts in that moment, until that process runs its program: a client that connects then is accepted, and reset.
///
/// # Panics
///
/// When something listens on every port of the range.
#[must_use]
pub fn free_port() -> u16 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let own = std::process::id() % (COUNT / APART) * APART;
    (0..COUNT)
        .map(|_| FIRST + (own + NEXT.fetch_add(1, Ordering::Relaxed)) % COUNT)
        .filter_map(|port| u16::try_from(port).ok())
        .find(|&port| TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err())
        .expect("a free port")
}

#[cfg(test)]
mod tests;
