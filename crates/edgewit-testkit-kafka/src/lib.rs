//! A Kafka broker for tests, in the process of the test: it keeps the messages it is given in memory, and answers what a
//! reader of a partition asks.

mod answers;
mod log;
mod sign_in;
mod tls;

use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
};

pub use kafka_protocol::records::Compression;

pub use sign_in::Users;
pub use tls::Certificates;

use log::Log;
use sign_in::SignIn;

/// Whom a broker lets in: everybody, unless it is told otherwise.
#[derive(Debug, Clone, Default)]
pub struct Doors {
    /// It speaks TLS with these.
    pub tls: Option<Certificates>,
    /// Clients show a certificate.
    pub asks_for_certificates: bool,
    /// Clients sign in as one of these.
    pub users: Option<Users>,
}

/// What a broker holds, and who is connected.
#[derive(Debug, Default)]
struct State {
    /// The partitions of each topic.
    topics: BTreeMap<String, Vec<Log>>,
    connected: Vec<TcpStream>,
    /// The client ids that were seen.
    clients: Vec<String>,
    /// Whether requests go without an answer.
    is_silent: bool,
    is_stopped: bool,
}

/// The broker, until it is dropped.
#[derive(Debug)]
pub struct Broker {
    port: u16,
    state: Arc<Mutex<State>>,
}

impl Default for Broker {
    fn default() -> Self {
        Self::start()
    }
}

impl Broker {
    /// Starts a broker without topics on a free port.
    ///
    /// # Panics
    ///
    /// No port is free.
    #[must_use]
    pub fn start() -> Self {
        Self::behind(Doors::default())
    }

    /// [`Broker::start`], for those whom `doors` let in.
    ///
    /// # Panics
    ///
    /// No port is free, or the certificates cannot be used.
    #[must_use]
    pub fn behind(doors: Doors) -> Self {
        let Doors {
            tls,
            asks_for_certificates,
            users,
        } = doors;
        let tls = tls.map(|certificates| certificates.config(asks_for_certificates));
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a free port");
        let port = listener.local_addr().expect("the port").port();
        let state = Arc::<Mutex<State>>::default();
        let shared = Arc::clone(&state);
        thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                let mut state = lock(&shared);
                if state.is_stopped {
                    return;
                }
                state.connected.extend(stream.try_clone());
                drop(state);
                let shared = Arc::clone(&shared);
                let sign_in = users.clone().map(SignIn::new);
                let tls = tls.clone();
                thread::spawn(move || match tls {
                    None => serve(stream, port, &shared, sign_in),
                    Some(config) => serve(tls::accept(config, stream), port, &shared, sign_in),
                });
            }
        });
        Self { port, state }
    }

    /// `host:port`, as a bootstrap server.
    #[must_use]
    pub fn address(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    /// Makes `topic` with this many empty partitions.
    pub fn topic(&self, topic: &str, partitions: usize) {
        let logs = std::iter::repeat_with(Log::default).take(partitions);
        self.lock().topics.insert(topic.to_owned(), logs.collect());
    }

    /// Adds `messages` to partition `partition` of `topic`, as one batch.
    pub fn send(&self, topic: &str, partition: usize, messages: &[&str]) {
        self.send_as(topic, partition, messages, Compression::None);
    }

    /// [`Broker::send`], compressed.
    pub fn send_as(&self, topic: &str, partition: usize, messages: &[&str], by: Compression) {
        self.with(topic, partition, |log| log.add(messages, by));
    }

    /// Adds a mark that is no message, as a transaction leaves.
    pub fn mark(&self, topic: &str, partition: usize) {
        self.with(topic, partition, Log::mark);
    }

    /// Adds `messages` in a transaction of `producer` that is not over yet, as [`Broker::send`].
    pub fn begin(&self, topic: &str, partition: usize, messages: &[&str], producer: i64) {
        self.with(topic, partition, |log| log.begin(messages, producer));
    }

    /// Ends the open transaction of `producer`: its messages count, or are given up.
    pub fn end(&self, topic: &str, partition: usize, producer: i64, is_kept: bool) {
        self.with(topic, partition, |log| log.end(producer, is_kept));
    }

    /// Removes the batches before the one with `offset`, as retention does.
    pub fn remove_before(&self, topic: &str, partition: usize, offset: i64) {
        self.with(topic, partition, |log| log.remove_before(offset));
    }

    /// Closes every connection; new ones are taken.
    pub fn disconnect(&self) {
        for stream in self.lock().connected.drain(..) {
            // It may be closed already.
            _ = stream.shutdown(Shutdown::Both);
        }
    }

    /// Leaves requests without an answer, or answers them again.
    pub fn silent(&self, is_silent: bool) {
        self.lock().is_silent = is_silent;
    }

    /// How the readers named themselves, each once.
    #[must_use]
    pub fn clients(&self) -> Vec<String> {
        self.lock().clients.clone()
    }

    fn with(&self, topic: &str, partition: usize, change: impl FnOnce(&mut Log)) {
        let mut state = self.lock();
        let logs = state.topics.get_mut(topic).expect("the topic");
        change(&mut logs[partition]);
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }
}

impl Drop for Broker {
    fn drop(&mut self) {
        self.lock().is_stopped = true;
        self.disconnect();
        // Wakes the thread that waits for a connection.
        _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Answers the requests of one connection until it ends.
fn serve(
    mut stream: impl Read + Write,
    port: u16,
    state: &Mutex<State>,
    mut sign_in: Option<SignIn>,
) {
    while let Ok(request) = frame(&mut stream) {
        let Some(answer) = answers::answer(request.into(), port, state, &mut sign_in) else {
            return;
        };
        let length = u32::try_from(answer.len()).expect("a short answer");
        let frame = [&length.to_be_bytes(), &*answer].concat();
        if lock(state).is_silent {
            continue;
        }
        if stream.write_all(&frame).is_err() || stream.flush().is_err() {
            return;
        }
    }
}

/// The next frame of `stream`.
fn frame(stream: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length);
    let mut frame = Vec::new();
    stream.take(length.into()).read_to_end(&mut frame)?;
    Ok(frame)
}
