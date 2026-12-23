//! A directory in the test: it finds entries by equality, checks passwords, and speaks TLS from the start or after
//! `StartTLS`.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use futures_util::{SinkExt as _, StreamExt as _};
use ldap3_proto::{
    LdapCodec, LdapFilter, LdapMsg, LdapPartialAttribute, LdapResultCode, LdapSearchResultEntry,
    LdapSearchScope,
    proto::{LdapBindCred, LdapBindResponse, LdapExtendedResponse, LdapOp, LdapResult},
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpListener,
};
use tokio_rustls::TlsAcceptor;
use tokio_util::codec::Framed;

/// The user who searches.
pub const READER: (&str, &str) = ("cn=reader", "changeme");

/// The DN, the attributes and the password (none without one) of what is in the directory.
type Known = (
    &'static str,
    &'static [(&'static str, &'static [&'static str])],
    &'static str,
);

pub const ENTRIES: &[Known] = &[
    (
        "cn=Ann,ou=people",
        &[
            ("uid", &["ann"]),
            ("memberOf", &["cn=named,ou=groups", "cn=gone,ou=groups"]),
            ("department", &["7"]),
            ("ou", &["by hand"]),
        ],
        "changeme-ann",
    ),
    ("cn=Bob (x),ou=people", &[("uid", &["bob"])], "changeme-bob"),
    ("uid=dup,ou=people", &[("uid", &["dup"])], "changeme-dup"),
    ("uid=dup,ou=other", &[("uid", &["dup"])], "changeme-dup"),
    ("uid=eve,ou=other", &[("uid", &["eve"])], "changeme-eve"),
    (
        "cn=admins,ou=groups",
        &[("cn", &["admins"]), ("member", &["cn=Ann,ou=people"])],
        "",
    ),
    (
        "cn=staff,ou=groups",
        &[
            ("cn", &["staff"]),
            ("member", &["cn=admins,ou=groups", "cn=Bob (x),ou=people"]),
        ],
        "",
    ),
    (
        "cn=all,ou=groups",
        &[
            ("cn", &["all"]),
            ("member", &["cn=staff,ou=groups", "cn=all,ou=groups"]),
        ],
        "",
    ),
    ("cn=named,ou=groups", &[("cn", &["named"])], ""),
    (
        "cn=seven,ou=groups",
        &[("cn", &["seven"]), ("member", &["7", "ann", "tokens"])],
        "",
    ),
];

#[derive(Clone)]
pub struct Fake {
    pub port: u16,
    /// How many connections and how many searches it got, and how many clients said goodbye.
    counts: Arc<(AtomicUsize, AtomicUsize, AtomicUsize)>,
}

impl Fake {
    /// Starts it, over TLS from the first byte or after `StartTLS` with an `acceptor`.
    pub async fn start(acceptor: Option<TlsAcceptor>, at_once: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fake = Self {
            port: listener.local_addr().unwrap().port(),
            counts: Arc::default(),
        };
        let own = fake.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                own.counts.0.fetch_add(1, Ordering::Relaxed);
                let (own, acceptor) = (own.clone(), acceptor.clone());
                tokio::spawn(async move {
                    match acceptor {
                        Some(acceptor) if at_once => {
                            if let Ok(stream) = acceptor.accept(stream).await {
                                own.serve(stream).await;
                            }
                        }
                        Some(acceptor) => {
                            if let Some(stream) = own.serve(stream).await
                                && let Ok(stream) = acceptor.accept(stream).await
                            {
                                own.serve(stream).await;
                            }
                        }
                        None => {
                            own.serve(stream).await;
                        }
                    }
                });
            }
        });
        fake
    }

    pub fn connections(&self) -> usize {
        self.counts.0.load(Ordering::Relaxed)
    }

    pub fn searches(&self) -> usize {
        self.counts.1.load(Ordering::Relaxed)
    }

    pub fn goodbyes(&self) -> usize {
        self.counts.2.load(Ordering::Relaxed)
    }

    /// Answers until the client leaves, or gives the stream back for TLS.
    async fn serve<S: AsyncRead + AsyncWrite + Unpin>(&self, stream: S) -> Option<S> {
        let mut framed = Framed::new(stream, LdapCodec::default());
        let mut is_reader = false;
        while let Some(Ok(message)) = framed.next().await {
            let mut answers = Vec::new();
            let mut to_tls = false;
            match message.op {
                LdapOp::BindRequest(bind) => {
                    let LdapBindCred::Simple(password) = bind.cred else {
                        return None;
                    };
                    is_reader = (bind.dn.as_str(), password.as_str()) == READER;
                    let is_right = is_reader
                        // As a real one does, and as nobody may rely on.
                        || password.is_empty()
                        || ENTRIES.iter().any(|(dn, _, own)| (*dn, *own) == (&bind.dn, &password));
                    answers.push(LdapOp::BindResponse(LdapBindResponse {
                        res: result(if is_right {
                            LdapResultCode::Success
                        } else {
                            LdapResultCode::InvalidCredentials
                        }),
                        saslcreds: None,
                    }));
                }
                LdapOp::SearchRequest(search) => {
                    self.counts.1.fetch_add(1, Ordering::Relaxed);
                    let is_in = |dn: &str| match search.scope {
                        LdapSearchScope::Base => dn == search.base,
                        _ => dn.ends_with(&search.base),
                    };
                    let found = ENTRIES.iter().filter(|(dn, attributes, _)| {
                        is_reader && is_in(dn) && holds(&search.filter, attributes)
                    });
                    for (dn, attributes, _) in found {
                        answers.push(LdapOp::SearchResultEntry(LdapSearchResultEntry {
                            dn: (*dn).to_owned(),
                            attributes: asked(attributes, &search.attrs),
                        }));
                    }
                    let is_there = ENTRIES.iter().any(|(dn, _, _)| is_in(dn));
                    answers.push(LdapOp::SearchResultDone(result(if !is_reader {
                        LdapResultCode::InsufficentAccessRights
                    } else if is_there {
                        LdapResultCode::Success
                    } else {
                        LdapResultCode::NoSuchObject
                    })));
                }
                LdapOp::ExtendedRequest(_) => {
                    to_tls = true;
                    answers.push(LdapOp::ExtendedResponse(LdapExtendedResponse {
                        res: result(LdapResultCode::Success),
                        name: None,
                        value: None,
                    }));
                }
                LdapOp::UnbindRequest => {
                    self.counts.2.fetch_add(1, Ordering::Relaxed);
                    return None;
                }
                _ => return None,
            }
            for op in answers {
                let answer = LdapMsg {
                    msgid: message.msgid,
                    op,
                    ctrl: Vec::new(),
                };
                framed.send(answer).await.ok()?;
            }
            if to_tls {
                return Some(framed.into_inner());
            }
        }
        None
    }
}

fn asked(
    attributes: &[(&'static str, &'static [&'static str])],
    names: &[String],
) -> Vec<LdapPartialAttribute> {
    let is_asked = |name: &str| names.iter().any(|asked| asked == "*" || asked == name);
    let asked = attributes.iter().filter(|(name, _)| is_asked(name));
    asked
        .map(|(name, values)| LdapPartialAttribute {
            atype: (*name).to_owned(),
            vals: values
                .iter()
                .map(|value| value.as_bytes().to_vec())
                .collect(),
        })
        .collect()
}

fn holds(filter: &LdapFilter, attributes: &[(&str, &[&str])]) -> bool {
    match filter {
        LdapFilter::Equality(name, wanted) => attributes
            .iter()
            .any(|(own, values)| own == name && values.contains(&wanted.as_str())),
        LdapFilter::Present(_) => true,
        _ => false,
    }
}

fn result(code: LdapResultCode) -> LdapResult {
    LdapResult {
        code,
        matcheddn: String::new(),
        message: String::new(),
        referral: Vec::new(),
    }
}
