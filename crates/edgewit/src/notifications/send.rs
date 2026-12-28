//! Sends a message to a channel (ADR 0194): as an HTTP request that follows no redirect, or as a mail to each address.

use std::time::Duration;

use edgewit_core::{aggs::zone::Zone, id, java_time::Pattern};
use edgewit_notifications::{
    channels::Channels,
    config::{Body, Email, Smtp, Tls},
    delivery::{Delivery, Status},
    message::{self, Message},
    smtp::{Login, Session, start_tls},
};
use tokio::time::timeout;

use super::{Notifier, connect::Stream, limits};
use crate::{contexts::limits::shown, outbound::exchange, security::audit::now_millis};

/// How long one message may take, with all its mails.
const PATIENCE: Duration = Duration::from_secs(60);

/// How mails write the time.
const DATE: &str = "EEE, dd MMM yyyy HH:mm:ss '+0000'";

impl Notifier {
    /// Sends `message` to channel `id` of `channels`, and says how it went.
    pub async fn deliver(&self, channels: &Channels, id: &str, message: &Message) -> Delivery {
        let entry = channels.get(id);
        let done = |status| Delivery::new(id, entry, status);
        let Some(config) = entry.map(|entry| &entry.config) else {
            return done(Status::new(404, format!("Channel {id} not found")));
        };
        if !config.body.is_channel() {
            return done(Status::new(404, "Channel not found"));
        }
        if !config.enabled {
            return done(Status::new(423, "The channel is muted"));
        }
        let limits = limits::get();
        let patience = PATIENCE.max(limits.connection + limits.answer);
        let sent = timeout(patience, async {
            if let Body::Email(email) = &config.body {
                return match self.mails(channels, email, message).await {
                    Ok(mails) => done(Status::new(200, "")).with_mails(mails),
                    Err(status) => done(status),
                };
            }
            let Some(request) = message.request(&config.body) else {
                return done(Status::new(404, "Channel not found"));
            };
            let kind = config.body.kind();
            done(self.request(request).await.unwrap_or_else(|why| {
                Status::new(500, format!("Failed to send {kind} message {why}"))
            }))
        });
        sent.await.unwrap_or_else(|_| {
            done(Status::new(
                504,
                format!("The channel did not answer within {}", shown(patience)),
            ))
        })
    }

    /// Sends `request`. The answer's body is not shown: a channel could name any server the node can reach.
    async fn request(&self, request: message::Request) -> Result<Status, String> {
        let url = &request.url;
        let https = url.scheme_str() == Some("https");
        let authority = url.authority().ok_or("the url has no host")?;
        let host = authority.host();
        let port = authority.port_u16().unwrap_or(if https { 443 } else { 80 });
        let stream = self.connector.open(host, port).await?;
        let stream: Box<dyn Stream> = if https {
            Box::new(self.connector.encrypt(host, stream).await?)
        } else {
            Box::new(stream)
        };
        let (method, headers) = (request.method, request.headers);
        let patience = limits::get().answer;
        let answer = exchange(stream, url, method, headers, request.body.into());
        let late = |_| format!("no answer within {}", shown(patience));
        let answer = timeout(patience, answer).await.map_err(late)??;
        let status = answer.status();
        let text = status.canonical_reason().unwrap_or("");
        if status.is_success() {
            Ok(Status::new(200, text))
        } else {
            Err(format!("Failed: {} {text}", status.as_u16()))
        }
    }

    /// Mails `message` to every address of `email`, and says how each went.
    async fn mails(
        &self,
        channels: &Channels,
        email: &Email,
        message: &Message,
    ) -> Result<Vec<(String, Status)>, Status> {
        let account = channels.get(&email.account).map(|entry| &entry.config);
        let Some((name, Body::Smtp(server))) = account.map(|config| (&config.name, &config.body))
        else {
            let gone = format!("the email account {} is not there", email.account);
            return Err(Status::new(404, gone));
        };
        let groups = email.groups.iter().filter_map(|id| channels.get(id));
        let grouped = groups.flat_map(|entry| match &entry.config.body {
            Body::Group(recipients) => recipients.as_slice(),
            _ => &[],
        });
        let mut recipients: Vec<&String> = Vec::new();
        for recipient in email.recipients.iter().chain(grouped) {
            if !recipients.contains(&recipient) {
                recipients.push(recipient);
            }
        }
        if recipients.is_empty() {
            return Ok(Vec::new());
        }
        let failed =
            |code, why: String| Status::new(code, format!("sendEmail Error, status:{why}"));
        let limits = limits::get();
        if limits.is_too_long(&message.title, &message.text) {
            let why = format!("Email size larger than {}", limits.mail);
            let all = recipients.into_iter();
            return Ok(all
                .map(|to| (to.clone(), Status::new(413, why.clone())))
                .collect());
        }
        let mut session = match self.sign_in(name, server).await {
            Ok(session) => session,
            Err(why) => {
                let all = recipients.into_iter();
                return Ok(all
                    .map(|to| (to.clone(), failed(503, why.clone())))
                    .collect());
            }
        };
        let date = Pattern::new(DATE)
            .map(|pattern| pattern.format(now_millis(), &Zone::UTC))
            .unwrap_or_default();
        let mut mails = Vec::new();
        for to in recipients {
            let status = match id::generate() {
                Err(err) => failed(500, err.to_string()),
                Ok(unique) => {
                    let mail = message.mail(&server.from, to, &date, &unique);
                    match session.send(&server.from, to, &mail).await {
                        Ok(()) => Status::new(200, "Success"),
                        Err(err) => failed(502, err.to_string()),
                    }
                }
            };
            mails.push((to.clone(), status));
        }
        session.close().await;
        Ok(mails)
    }

    /// A session at `server`, with the login that `notifications.email.<name>` holds, if it does. Only
    /// the host that is configured with the login gets it.
    async fn sign_in(&self, name: &str, server: &Smtp) -> Result<Session<Box<dyn Stream>>, String> {
        let host = &server.host;
        let login = match self.logins.get(name) {
            None => None,
            Some(login) if login.host.eq_ignore_ascii_case(host) => Some(Login {
                user: login.user.clone(),
                password: login.password.read()?,
            }),
            Some(_) => {
                return Err(format!(
                    "{host} is not notifications.email.{name}.host, so it gets no login"
                ));
            }
        };
        let stream = self.connector.open(host, server.port).await?;
        let stream: Box<dyn Stream> = match server.tls {
            Tls::None => Box::new(stream),
            Tls::Ssl => Box::new(self.connector.encrypt(host, stream).await?),
            Tls::StartTls => {
                let stream = start_tls(stream).await.map_err(|err| err.to_string())?;
                Box::new(self.connector.encrypt(host, stream).await?)
            }
        };
        let greeted = server.tls == Tls::StartTls;
        Session::open(stream, greeted, login.as_ref())
            .await
            .map_err(|err| err.to_string())
    }
}

#[cfg(test)]
mod tests;
