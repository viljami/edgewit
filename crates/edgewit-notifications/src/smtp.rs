//! The part of SMTP (RFC 5321) that hands mails to a mail server, over a connection the caller opened. A caller that
//! wants `STARTTLS` calls [`start_tls`] first, encrypts the connection, and goes on with [`Session::open`].

use std::io;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use tokio::io::{AsyncBufReadExt as _, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader};

/// The longest answer of a server that is read.
const LONGEST: usize = 64 * 1024;

/// How this client names itself.
const NAME: &str = "edgewit";

/// Who signs in at a mail server.
#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub user: String,
    pub password: String,
}

/// A connection whose server is ready for mails.
#[derive(Debug)]
pub struct Session<S>(Connection<S>);

#[derive(Debug)]
struct Connection<S>(BufReader<S>);

/// What a server answered: its code and its lines.
#[derive(Debug)]
struct Answer {
    code: u16,
    lines: Vec<String>,
}

impl Answer {
    /// This answer if its code is one of `codes`.
    fn expect(self, codes: &[u16]) -> io::Result<Self> {
        if codes.contains(&self.code) {
            Ok(self)
        } else {
            Err(io::Error::other(self.to_string()))
        }
    }
}

impl std::fmt::Display for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.code, self.lines.join(" "))
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Connection<S> {
    async fn answer(&mut self) -> io::Result<Answer> {
        let mut lines = Vec::new();
        let mut read = 0;
        loop {
            let mut line = Vec::new();
            loop {
                let part = self.0.fill_buf().await?;
                if part.is_empty() {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                let end = part.iter().position(|byte| *byte == b'\n').map(|at| at + 1);
                let taken = end.unwrap_or(part.len());
                line.extend_from_slice(&part[..taken]);
                self.0.consume(taken);
                read += taken;
                if read > LONGEST {
                    return Err(io::Error::other("the server's answer is too long"));
                }
                if end.is_some() {
                    break;
                }
            }
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end();
            let (code, rest) = line.split_at_checked(3).unwrap_or((line, ""));
            let code = code
                .parse::<u16>()
                .map_err(|_| io::Error::other("the server does not speak SMTP"))?;
            lines.push(rest.get(1..).unwrap_or_default().to_owned());
            if !rest.starts_with('-') {
                return Ok(Answer { code, lines });
            }
        }
    }

    async fn ask(&mut self, line: &str) -> io::Result<Answer> {
        let stream = self.0.get_mut();
        stream.write_all(format!("{line}\r\n").as_bytes()).await?;
        stream.flush().await?;
        self.answer().await
    }

    /// Says hello, and answers what the server can do.
    async fn hello(&mut self) -> io::Result<Answer> {
        self.ask(&format!("EHLO {NAME}")).await?.expect(&[250])
    }
}

/// Asks the server at the other end of `stream` to go on encrypted.
///
/// # Errors
///
/// The connection breaks, or the server cannot.
pub async fn start_tls<S: AsyncRead + AsyncWrite + Unpin>(stream: S) -> io::Result<S> {
    let mut connection = Connection(BufReader::new(stream));
    connection.answer().await?.expect(&[220])?;
    connection.hello().await?;
    connection.ask("STARTTLS").await?.expect(&[220])?;
    // What came before the handshake may be from anyone on the way, who would speak for the server with it.
    if !connection.0.buffer().is_empty() {
        return Err(io::Error::other(
            "the server answered before the connection was encrypted",
        ));
    }
    Ok(connection.0.into_inner())
}

impl<S: AsyncRead + AsyncWrite + Unpin> Session<S> {
    /// Signs in at the server at the other end of `stream`, if there is a `login`. `greeted` says that
    /// [`start_tls`] has read the server's greeting.
    ///
    /// # Errors
    ///
    /// The connection breaks, or the server does not take the login.
    pub async fn open(stream: S, greeted: bool, login: Option<&Login>) -> io::Result<Self> {
        let mut connection = Connection(BufReader::new(stream));
        if !greeted {
            connection.answer().await?.expect(&[220])?;
        }
        let can = connection.hello().await?;
        if let Some(login) = login {
            sign_in(&mut connection, &can, login).await?;
        }
        Ok(Self(connection))
    }

    /// Hands over `mail`, which [`crate::message::Message::mail`] wrote.
    ///
    /// # Errors
    ///
    /// The connection breaks, or the server does not take the mail; then it can still take others.
    pub async fn send(&mut self, from: &str, to: &str, mail: &str) -> io::Result<()> {
        let sent = self.try_send(from, to, mail).await;
        if sent.is_err() {
            let _ = self.0.ask("RSET").await;
        }
        sent
    }

    async fn try_send(&mut self, from: &str, to: &str, mail: &str) -> io::Result<()> {
        let connection = &mut self.0;
        connection
            .ask(&format!("MAIL FROM:<{from}>"))
            .await?
            .expect(&[250])?;
        connection
            .ask(&format!("RCPT TO:<{to}>"))
            .await?
            .expect(&[250, 251])?;
        connection.ask("DATA").await?.expect(&[354])?;
        // No line of a mail starts with a dot: its headers have names, its text is base64.
        connection.ask(&format!("{mail}.")).await?.expect(&[250])?;
        Ok(())
    }

    /// Ends the session. The mails have arrived, so it does not matter how this goes.
    pub async fn close(mut self) {
        let _ = self.0.ask("QUIT").await;
    }
}

/// Signs in with the first way that `can`, the server's answer to the hello, names.
async fn sign_in<S: AsyncRead + AsyncWrite + Unpin>(
    connection: &mut Connection<S>,
    can: &Answer,
    login: &Login,
) -> io::Result<()> {
    let ways = can.lines.iter().find_map(|line| {
        let line = line.to_ascii_uppercase();
        line.strip_prefix("AUTH ").map(str::to_owned)
    });
    let ways = ways.unwrap_or_default();
    let ways: Vec<&str> = ways.split_whitespace().collect();
    if ways.contains(&"PLAIN") {
        let both = STANDARD.encode(format!("\0{}\0{}", login.user, login.password));
        connection
            .ask(&format!("AUTH PLAIN {both}"))
            .await?
            .expect(&[235])?;
    } else if ways.contains(&"LOGIN") {
        connection.ask("AUTH LOGIN").await?.expect(&[334])?;
        connection
            .ask(&STANDARD.encode(&login.user))
            .await?
            .expect(&[334])?;
        connection
            .ask(&STANDARD.encode(&login.password))
            .await?
            .expect(&[235])?;
    } else {
        return Err(io::Error::other(
            "the server takes no password here (AUTH PLAIN or LOGIN)",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
