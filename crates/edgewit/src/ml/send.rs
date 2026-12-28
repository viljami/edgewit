//! Calls model servers: each request over a connection of its own, to an address that was checked, without following
//! redirects, and again when the server says that it is busy and the connector allows that.

use std::time::{Duration, Instant};

use axum::{
    body::Bytes,
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header},
};
use edgewit_core::{aggs::zone::Zone, java_time::Pattern};
use edgewit_ml::{
    Refusal,
    client::ClientConfig,
    connector::{Aws, Connector},
    pre::Input,
    predict::{Plan, Request, plan},
    tensor::Output,
};
use edgewit_objectstore::s3::sign::{Credentials, Signed, authorization_for, encode, sha256_hex};
use http_body_util::{BodyExt, Limited};
use hyper::{Response, body::Incoming};
use tokio::time::timeout;

use super::{Ml, settings};
use crate::{
    cluster::route::percent_decode,
    cluster_settings::Store,
    notifications::connect::{Failure, Stream},
    outbound::{exchange, host},
    security::audit::now_millis,
};

/// The most bytes that an answer may have.
pub(super) const MAX_ANSWER: usize = 100 * 1024 * 1024;

/// How signatures write the time.
const DATE: &str = "yyyyMMdd'T'HHmmss'Z'";

/// The header in which services of AWS name an error.
const AWS_ERROR: &str = "x-amzn-errortype";

/// A server's answer.
struct Answer {
    status: StatusCode,
    /// It asks to be called later.
    is_busy: bool,
    body: Bytes,
}

pub(super) fn failed(why: &str) -> Refusal {
    Refusal::status(500, format!("Error communicating with remote model: {why}"))
}

impl Ml {
    /// What the model behind `connector` says to `input`: an output for each request that it takes, if `may` lets it
    /// through.
    ///
    /// # Errors
    ///
    /// The call cannot be made, or the server refuses it.
    pub async fn call(
        &self,
        settings: &Store,
        connector: &Connector,
        input: &Input,
        may: &(dyn Fn() -> Result<(), Refusal> + Sync),
    ) -> Result<Vec<Output>, Refusal> {
        let plan = self.planned(settings, connector, input)?;
        for _ in &plan.requests {
            may()?;
        }
        let aws = connector.aws()?;
        let config = connector.client_config.clone().unwrap_or_default();
        let is_private = settings.is_on(settings::PRIVATE);
        let calls = plan
            .requests
            .iter()
            .map(|request| self.answered(&plan, request, aws.as_ref(), &config, is_private));
        futures_util::future::try_join_all(calls).await
    }

    /// How the model behind `connector` is asked for `input`.
    pub(super) fn planned(
        &self,
        settings: &Store,
        connector: &Connector,
        input: &Input,
    ) -> Result<Plan, Refusal> {
        if !settings.is_on(settings::REMOTE) {
            return Err(settings::disabled(
                "Remote Inference",
                "plugins.ml_commons.remote_inference_enabled",
            ));
        }
        let plan = plan(connector, input)?;
        for request in &plan.requests {
            // What a call brings can be part of the URL.
            self.trusted.check(settings, &request.url)?;
        }
        Ok(plan)
    }

    /// The output of one request, tried again as `config` says.
    async fn answered(
        &self,
        plan: &Plan,
        request: &Request,
        aws: Option<&Aws>,
        config: &ClientConfig,
        is_private: bool,
    ) -> Result<Output, Refusal> {
        let started = Instant::now();
        let most = Duration::from_secs(config.retry_timeout_seconds);
        let mut tried = 0;
        loop {
            let answer = self.once(request, aws, config, is_private).await?;
            let random = u64::from(started.elapsed().subsec_nanos());
            let wait = config.wait(tried, random).map(Duration::from_millis);
            match wait.filter(|wait| answer.is_busy && started.elapsed() + *wait < most) {
                Some(wait) => tokio::time::sleep(wait).await,
                None => return plan.read(answer.status.as_u16(), &answer.body),
            }
            tried += 1;
        }
    }

    /// Sends a request, whose answer has begun to come.
    pub(super) async fn begin(
        &self,
        request: &Request,
        aws: Option<&Aws>,
        config: &ClientConfig,
        is_private: bool,
    ) -> Result<Response<Incoming>, Refusal> {
        let url = address(&request.url)?;
        let method = Method::from_bytes(request.method.as_bytes())
            .map_err(|_| Refusal::bad(format!("unsupported http method {}", request.method)))?;
        let mut headers = headers(&request.headers)?;
        if let Some(aws) = aws {
            sign(&mut headers, aws, &method, &url, request.body.as_bytes())?;
        }
        let https = url.scheme_str() == Some("https");
        let name = url.host().unwrap_or_default();
        let port = url.port_u16().unwrap_or(if https { 443 } else { 80 });
        let patience = Duration::from_secs(config.connection_timeout);
        let opened = self
            .connections
            .open_within(name, port, patience, is_private);
        let stream = opened.await.map_err(|failure| match failure {
            Failure::Private => Refusal::bad(format!(
                "Remote inference host name has private ip address: {name}"
            )),
            failure => failed(&failure.why()),
        })?;
        let stream: Box<dyn Stream> = if https {
            let encrypted = self.connections.encrypt(name, stream).await;
            Box::new(encrypted.map_err(|why| failed(&why))?)
        } else {
            Box::new(stream)
        };
        let body = Bytes::from(request.body.clone());
        let sent = exchange(stream, &url, method, headers, body);
        within(config, async { sent.await.map_err(|why| failed(&why)) }).await
    }

    async fn once(
        &self,
        request: &Request,
        aws: Option<&Aws>,
        config: &ClientConfig,
        is_private: bool,
    ) -> Result<Answer, Refusal> {
        let answer = self.begin(request, aws, config, is_private).await?;
        within(config, read(answer)).await
    }
}

/// The whole of an `answer`.
async fn read(answer: Response<Incoming>) -> Result<Answer, Refusal> {
    let status = answer.status();
    let named = answer.headers().get(AWS_ERROR);
    let is_throttled = named
        .and_then(|named| named.to_str().ok())
        .is_some_and(|named| named.contains("Throttling"));
    let body = Limited::new(answer.into_body(), MAX_ANSWER).collect().await;
    Ok(Answer {
        status,
        is_busy: is_throttled || status == StatusCode::TOO_MANY_REQUESTS,
        body: body.map_err(|err| failed(&err.to_string()))?.to_bytes(),
    })
}

/// What comes of `work`, which waits for a server no longer than `config` says.
pub(super) async fn within<T>(
    config: &ClientConfig,
    work: impl Future<Output = Result<T, Refusal>>,
) -> Result<T, Refusal> {
    let patience = Duration::from_secs(config.read_timeout);
    let done = timeout(patience, work).await;
    let late = || failed(&format!("no answer within {} seconds", patience.as_secs()));
    done.unwrap_or_else(|_| Err(late()))
}

/// `url` as an address to call.
fn address(url: &str) -> Result<Uri, Refusal> {
    let wrong = "Encountered error when trying to create uri from endpoint in ml connector. Please update the \
                 endpoint in connection configuration: ";
    let address = url.parse::<Uri>().map_err(|_| Refusal::bad(wrong))?;
    let is_web = matches!(address.scheme_str(), Some("http" | "https"));
    if !is_web || address.host().is_none_or(str::is_empty) {
        return Err(Refusal::bad(wrong));
    }
    if address
        .authority()
        .is_some_and(|authority| authority.as_str().contains('@'))
    {
        return Err(Refusal::bad(
            "Connector URL must not contain user information",
        ));
    }
    Ok(address)
}

fn headers(written: &[(String, String)]) -> Result<HeaderMap, Refusal> {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    for (name, value) in written {
        // The value can be a credential, so it is not named.
        let wrong = || Refusal::bad(format!("The header '{name}' cannot be sent"));
        let key = HeaderName::try_from(name.as_str()).map_err(|_| wrong())?;
        let mut value = HeaderValue::try_from(value.as_str()).map_err(|_| wrong())?;
        value.set_sensitive(true);
        headers.insert(key, value);
    }
    Ok(headers)
}

/// Signs a request as `aws` says.
fn sign(
    headers: &mut HeaderMap,
    aws: &Aws,
    method: &Method,
    url: &Uri,
    body: &[u8],
) -> Result<(), Refusal> {
    let date = Pattern::new(DATE)
        .map(|pattern| pattern.format(now_millis(), &Zone::UTC))
        .unwrap_or_default();
    let payload_hash = sha256_hex(body);
    let mut signed = vec![
        ("host".to_owned(), host(url).map_err(|why| failed(&why))?),
        ("x-amz-content-sha256".to_owned(), payload_hash.clone()),
        ("x-amz-date".to_owned(), date.clone()),
    ];
    if let Some(token) = &aws.session_token {
        signed.push(("x-amz-security-token".to_owned(), token.clone()));
    }
    let pairs = url.query().unwrap_or_default().split('&');
    let query: Vec<(String, String)> = pairs
        .filter(|pair| !pair.is_empty())
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
        .map(|(name, value)| (percent_decode(name), percent_decode(value)))
        .collect();
    let credentials = Credentials {
        access_key: aws.access_key.clone(),
        secret_key: aws.secret_key.clone(),
        session_token: aws.session_token.clone(),
    };
    let request = Signed {
        method: method.as_str(),
        path: &encode(url.path(), false),
        query: &query,
        headers: &signed,
        payload_hash: &payload_hash,
        amz_date: &date,
        region: &aws.region,
    };
    let authorization = authorization_for(&aws.service, &credentials, &request);
    signed.push(("authorization".to_owned(), authorization));
    let signed: Vec<(String, String)> = signed
        .into_iter()
        .filter(|(name, _)| name != "host")
        .collect();
    let made = self::headers(&signed)?;
    headers.extend(made.into_iter().filter(|(name, _)| {
        name.as_ref()
            .is_some_and(|name| *name != header::CONTENT_TYPE)
    }));
    Ok(())
}

#[cfg(test)]
mod tests;
