//! Who sends a request (ADR 0172): the API key it holds, or else the user that the first of the authentication domains
//! of `config.yml` that takes its credentials names. Without that file, HTTP Basic with internal users.

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    extract::Request,
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_security::{
    Security, Subject, apitoken,
    authc::{Authc, Domain, Jwt, Method},
    certificate::Certificate,
    jwt::{self, Token},
    lockout::Lockout,
    user::User,
};

use super::{Layer, audit, directory::Away, methods::Methods, negotiate, proxied, saml::Exchange};

/// The URL parameter by which a client, such as Dashboards, asks to be [`User::anonymous`].
const AUTH_TYPE: &str = "auth_type";

/// What OpenSearch's security plugin asks for with a 401.
enum Challenge {
    Basic,
    Bearer,
    /// A Kerberos ticket.
    Negotiate,
    /// To sign in at a SAML identity provider: the whole header.
    Saml(String),
}

/// What credentials are good for.
pub enum SignedIn {
    /// The request runs as this user.
    Subject(Arc<Subject>),
    /// The request runs as this user, on whose behalf the cluster issued a token (ADR 0399).
    OnBehalf(Arc<Subject>),
    /// The request asked for this token, by which the user signs in from now on.
    Token(String),
}

/// Where a request may carry credentials: its headers and URL query as they came.
pub struct Credentials {
    headers: HeaderMap,
    query: Option<String>,
    /// The answer of a SAML identity provider, to exchange for a token.
    exchange: Option<Exchange>,
    /// Whether it carries any.
    any: bool,
    /// Whether it may run as [`User::anonymous`] when no domain finds credentials in it.
    is_anonymous: bool,
    /// What a proxy says about the user, or somebody who is none: only with `is_proxied` it counts.
    proxied: Vec<(String, String)>,
    /// Whether it came through a proxy that the configuration knows.
    is_proxied: bool,
    /// The certificate that the client showed in the TLS handshake.
    certificate: Option<Arc<Certificate>>,
}

/// Why a request is not signed in, and what the 401 asks the client for.
pub struct Refusal {
    challenge: Option<Challenge>,
    /// Whether it carries a JSON Web Token, a Kerberos ticket or a SAML answer. Nobody can guess a signature, so such a request does not count as a failed
    /// login: the tokens of many users may expire behind the one address of Dashboards.
    is_token: bool,
    /// Whether a directory that may know the user did not answer. The password may be right, so this does not count
    /// either, unless it is that of an internal user.
    is_away: bool,
}

impl Credentials {
    /// The credentials of `request`, which came through a known proxy if it `is_proxied`. A token in the URL, or in a header
    /// of its own, and the headers of a proxy are taken out of the request: no handler, log or sidecar plugin sees them.
    pub async fn take(authc: &Authc, request: &mut Request, is_proxied: bool) -> Self {
        let exchange = Exchange::take(authc, request).await;
        let mut taken = Self {
            headers: HeaderMap::new(),
            query: request.uri().query().map(str::to_owned),
            any: exchange.is_some(),
            exchange,
            is_anonymous: authc.anonymous && asks_for_nobody(request),
            proxied: Vec::new(),
            is_proxied,
            certificate: request.extensions().get().cloned(),
        };
        if authc.anonymous
            && let Some(uri) = without(request.uri(), AUTH_TYPE)
        {
            *request.uri_mut() = uri;
        }
        let authorization = request.headers().get(header::AUTHORIZATION);
        if let Some(value) = authorization {
            taken.headers.insert(header::AUTHORIZATION, value.clone());
        }
        for domain in &authc.domains {
            let jwt = match &domain.method {
                Method::Jwt(jwt) => jwt,
                Method::Proxy(proxy) => {
                    taken.proxied.extend(proxied::take(proxy, request));
                    continue;
                }
                _ => continue,
            };
            if let Ok(name) = header::HeaderName::try_from(jwt.header.as_str())
                && name != header::AUTHORIZATION
                && let Some(value) = request.headers_mut().remove(&name)
            {
                taken.headers.insert(name, value);
            }
            if let Some(parameter) = &jwt.parameter
                && let Some(uri) = without(request.uri(), parameter)
            {
                *request.uri_mut() = uri;
                taken.any = true;
            }
        }
        taken.any |= !taken.headers.is_empty();
        taken
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }
}

/// Whether `request` has no credentials in the usual place, or says that it wants to be anonymous.
fn asks_for_nobody(request: &Request) -> bool {
    let mut pairs = request.uri().query().unwrap_or_default().split('&');
    match pairs.find_map(|pair| pair.strip_prefix(AUTH_TYPE)?.strip_prefix('=')) {
        Some(kind) => kind == "anonymous",
        None => !request.headers().contains_key(header::AUTHORIZATION),
    }
}

/// `uri` without the query parameter `parameter`; `None` when it has none.
fn without(uri: &Uri, parameter: &str) -> Option<Uri> {
    let query = uri.query()?;
    let is_other = |pair: &&str| pair.split('=').next() != Some(parameter);
    let kept: Vec<&str> = query.split('&').filter(is_other).collect();
    if kept.len() == query.split('&').count() {
        return None;
    }
    let path = match kept.as_slice() {
        [] => uri.path().to_owned(),
        kept => format!("{}?{}", uri.path(), kept.join("&")),
    };
    let mut parts = uri.clone().into_parts();
    parts.path_and_query = Some(path.parse().ok()?);
    Uri::from_parts(parts).ok()
}

impl Layer {
    /// The user that `credentials` sign in with one of `methods`, as the security plugin finds it: each domain in order takes the credentials
    /// it knows; one that asks for its own ends the search when they are missing.
    ///
    /// # Errors
    ///
    /// The refusal, when no domain takes them.
    pub async fn authenticate(
        &self,
        methods: &Methods,
        credentials: &Credentials,
        host: Option<IpAddr>,
    ) -> Result<SignedIn, Refusal> {
        let authorization = credentials.header("authorization");
        if let Some(token) = authorization.and_then(apitoken::from_header) {
            let subject = self.tokens.sign_in(self, token).map(Arc::new);
            let subject = subject.map(SignedIn::Subject);
            return subject.ok_or(refusal(&methods.authc.domains));
        }
        if let Some(subject) = authorization.and_then(|value| self.on_behalf(value, host)) {
            return Ok(SignedIn::OnBehalf(subject));
        }
        let (mut is_token, mut is_away) = (false, false);
        // As with the plugin, a token that is refused is no credentials, and a wrong password is.
        let mut is_anonymous = credentials.is_anonymous;
        for (at, domain) in methods.authc.domains.iter().enumerate() {
            // A name that is not to be had ends the search. Domains after this one are not asked for.
            let reserved = |is_token| Refusal {
                is_token,
                ..refusal(&methods.authc.domains[..=at])
            };
            let (found, subject) = match &domain.method {
                Method::Internal | Method::Ldap(_) => match authorization.and_then(basic) {
                    Some(credentials) => {
                        is_anonymous = false;
                        let subject = self.password((methods, domain), credentials, host).await;
                        is_away |= subject.is_err();
                        (true, subject.unwrap_or_default())
                    }
                    None => (false, None),
                },
                Method::Jwt(jwt) => {
                    let user = token_user(methods, &domain.name, jwt, credentials).await;
                    let found = user.is_some();
                    is_token |= found;
                    let subject = match user {
                        Some(Ok(user)) if user.is_reserved() => return Err(reserved(true)),
                        Some(Ok(user)) => Some(self.admit(methods, user, host).await),
                        _ => None,
                    };
                    (found, subject)
                }
                Method::Proxy(_) | Method::ClientCert(_) | Method::Kerberos(_) => {
                    is_token |= authorization.and_then(negotiate::token).is_some();
                    let subject = match named_user(methods, domain, credentials) {
                        Some(user) if user.is_reserved() => return Err(reserved(is_token)),
                        Some(user) => Some(self.admit(methods, user, host).await),
                        None => None,
                    };
                    (false, subject)
                }
                Method::Saml(saml) => {
                    if let Some(exchange) = &credentials.exchange {
                        is_token = true;
                        if let Some(token) = methods.saml_token(domain, saml, exchange).await {
                            return Ok(SignedIn::Token(token));
                        }
                    }
                    let token = authorization.and_then(jwt::bearer);
                    is_token |= token.is_some();
                    let user = token.and_then(|token| saml.user(token, now()).ok());
                    let subject = match user {
                        Some(user) => Some(self.admit(methods, user, host).await),
                        None => None,
                    };
                    // As with the plugin, credentials that this domain does not take are none.
                    (false, subject)
                }
            };
            if let Some(subject) = subject {
                return Ok(SignedIn::Subject(subject));
            }
            if !found && domain.challenge && !is_anonymous {
                let challenge = match &domain.method {
                    Method::Saml(saml) => methods
                        .saml_challenge(domain, saml)
                        .await
                        .map(Challenge::Saml),
                    method => challenge(method),
                };
                if challenge.is_some() {
                    return Err(Refusal {
                        challenge,
                        is_token,
                        is_away,
                    });
                }
            }
        }
        if is_anonymous {
            let config = self.security.config();
            let subject = self.security.subject(&config, User::anonymous(), host);
            return Ok(SignedIn::Subject(Arc::new(subject)));
        }
        Err(Refusal {
            is_token,
            is_away,
            ..refusal(&methods.authc.domains)
        })
    }

    /// What `user`, whom a token, a ticket, a proxy or a certificate names, may do.
    pub(super) async fn admit(
        &self,
        methods: &Methods,
        user: User,
        host: Option<IpAddr>,
    ) -> Arc<Subject> {
        let user = methods.directories.with_roles(user, None).await;
        let config = self.security.config();
        Arc::new(self.security.subject(&config, user, host))
    }

    /// The user that a name and a password sign in through `domain`, `None` when they are wrong.
    async fn password(
        &self,
        (methods, domain): (&Methods, &Domain),
        (name, password): (String, String),
        host: Option<IpAddr>,
    ) -> Result<Option<Arc<Subject>>, Away> {
        if let Some(subject) = self.security.cached(&name, &password, host) {
            return Ok(Some(subject));
        }
        let config = self.security.config();
        let (user, entry) = if let Method::Ldap(_) = &domain.method {
            match methods
                .directories
                .sign_in(&domain.name, &name, &password)
                .await?
            {
                Some((user, entry)) => (user, Some(entry)),
                None => return Ok(None),
            }
        } else {
            let (config, name, password) = (Arc::clone(&config), name.clone(), password.clone());
            let Ok(_permit) = self.checks.acquire().await else {
                return Ok(None);
            };
            let check = move || Security::verify(&config, &name, &password);
            match tokio::task::spawn_blocking(check).await {
                Ok(Some(user)) => (user, None),
                _ => return Ok(None),
            }
        };
        let user = methods.directories.with_roles(user, entry).await;
        let credentials = (name.as_str(), password.as_str());
        Ok(Some(self.security.admit(&config, credentials, user, host)))
    }
}

/// The user whom a proxy, a certificate or a Kerberos ticket names to `domain`.
fn named_user(methods: &Methods, domain: &Domain, credentials: &Credentials) -> Option<User> {
    match &domain.method {
        Method::Proxy(proxy) if credentials.is_proxied => proxy.user(&credentials.proxied),
        Method::ClientCert(domain) => domain.user(credentials.certificate.as_ref()?),
        Method::Kerberos(kerberos) => {
            let token = negotiate::token(credentials.header("authorization")?)?;
            let name = negotiate::name(methods.acceptor.as_ref(), &domain.name, token, now())?;
            Some(kerberos.user(&name))
        }
        _ => None,
    }
}

/// The user that the token in `credentials` signs in through the domain `domain`; `None` without a token.
async fn token_user(
    methods: &Methods,
    domain: &str,
    jwt: &Jwt,
    credentials: &Credentials,
) -> Option<Result<User, jwt::Refusal>> {
    let header = |name: &str| credentials.header(name);
    let token = jwt.token(header, credentials.query.as_deref())?;
    let user = match Token::read(token) {
        Ok(token) => {
            let keys = methods.providers.keys(domain, &token).await;
            jwt.user(&token, &keys, now())
        }
        Err(why) => Err(why),
    };
    if let Err(why) = &user {
        tracing::debug!("{domain}: the token is refused: {why}");
    }
    Some(user)
}

/// Seconds since 1970.
pub(super) fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
    })
}

/// What a domain asks for. A SAML provider must be asked first, so a client that is not to keep this node busy is not
/// sent there.
fn challenge(method: &Method) -> Option<Challenge> {
    match method {
        Method::Internal | Method::Ldap(_) => Some(Challenge::Basic),
        Method::Jwt(_) => Some(Challenge::Bearer),
        Method::Kerberos(_) => Some(Challenge::Negotiate),
        Method::Saml(_) | Method::Proxy(_) | Method::ClientCert(_) => None,
    }
}

/// The refusal of credentials that no domain took: it asks for those of the first domain that asks at all.
fn refusal(domains: &[Domain]) -> Refusal {
    let mut asking = domains.iter().filter(|domain| domain.challenge);
    Refusal {
        challenge: asking.find_map(|domain| challenge(&domain.method)),
        is_token: false,
        is_away: false,
    }
}

/// The 401 for a client whose credentials are not even looked at.
#[must_use]
pub fn refuse_unchecked(authc: &Authc) -> Response {
    refusal(&authc.domains).into_response()
}

impl IntoResponse for Refusal {
    /// OpenSearch's 401: its body depends on what it asks for.
    fn into_response(self) -> Response {
        let (body, challenge) = match self.challenge {
            None => ("Authentication finally failed", None),
            Some(Challenge::Basic) => (
                "Unauthorized",
                Some(r#"Basic realm="OpenSearch Security""#.to_owned()),
            ),
            Some(Challenge::Bearer) => {
                ("", Some(r#"Bearer realm="OpenSearch Security""#.to_owned()))
            }
            Some(Challenge::Negotiate) => (
                r#"{"error":{"header":{"WWW-Authenticate":"Negotiate"}}}"#,
                Some("Negotiate".to_owned()),
            ),
            Some(Challenge::Saml(header)) => ("", Some(header)),
        };
        let mut response = (StatusCode::UNAUTHORIZED, body).into_response();
        if body.starts_with('{') {
            let json = HeaderValue::from_static("application/json; charset=UTF-8");
            response.headers_mut().insert(header::CONTENT_TYPE, json);
        }
        if let Some(Ok(challenge)) = challenge.map(HeaderValue::try_from) {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, challenge);
        }
        response
    }
}

/// The 401 for a request whose `credentials` are missing or wrong, logged and counted against its client, and recorded
/// as `FAILED_LOGIN`.
pub async fn failed(
    layer: &Layer,
    scope: Option<audit::Scope>,
    peer: Option<SocketAddr>,
    request: Request,
    (credentials, refusal): (Credentials, Refusal),
) -> Response {
    let authorization = credentials.header("authorization");
    let name = authorization.and_then(basic).map(|(name, _)| name);
    if credentials.any {
        // Never the password or the token itself. The name is the client's text, so it is logged escaped.
        let address = peer.map_or_else(|| "unknown".to_owned(), |peer| peer.ip().to_string());
        let what = match &name {
            Some(name) => format!("for user {name:?}"),
            None if authorization.and_then(apitoken::from_header).is_some() => {
                "with an unknown, expired or revoked API key".to_owned()
            }
            None if refusal.is_token => {
                "with a token, a ticket or a SAML answer that is not valid".to_owned()
            }
            None => "with a malformed Authorization header".to_owned(),
        };
        tracing::warn!("failed login {what} from {address}");
        let is_internal = |name: &String| layer.security.config().internal_users.contains_key(name);
        let counts = match &name {
            Some(name) => !refusal.is_away || is_internal(name),
            None => !refusal.is_token,
        };
        if let Some(peer) = peer.filter(|_| counts) {
            count_failure(&layer.lockout, peer.ip());
            if let Some(context) = layer.cluster.get() {
                crate::cluster::logins::tell(context, peer.ip());
            }
        }
    }
    if let Some(scope) = scope {
        scope.read_body(request).await;
        scope.failed_login(name.as_deref());
    }
    refusal.into_response()
}

/// Counts a failed login of `client` in `lockout`, and logs when that blocks it.
pub fn count_failure(lockout: &Lockout, client: IpAddr) {
    if lockout.fail(client, Instant::now()) {
        tracing::warn!(
            "blocking {client} for {} s after {} failed logins",
            edgewit_security::lockout::BLOCK_EXPIRY.as_secs(),
            edgewit_security::lockout::ALLOWED_TRIES
        );
    }
}

/// The user name and password of an HTTP Basic `Authorization` header. The scheme is case-insensitive.
fn basic(value: &str) -> Option<(String, String)> {
    let (scheme, credentials) = value.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = String::from_utf8(STANDARD.decode(credentials.trim()).ok()?).ok()?;
    let (name, password) = decoded.split_once(':')?;
    Some((name.to_owned(), password.to_owned()))
}
