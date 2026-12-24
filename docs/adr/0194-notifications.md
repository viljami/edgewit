# 0194. Notification channels

Status: accepted. Spec §5 (`_plugins/_notifications`), §6 (`notifications.*`). Prepares ADR 0195 (alerting).

## Context

A monitor, or a policy that fails, is of use only when somebody hears of it. OpenSearch has a plugin for that:
`_plugins/_notifications` keeps *configurations*, which are channels (Slack, Microsoft Teams, Amazon Chime, a webhook,
email), mail servers and groups of addresses, and sends messages to channels by id. Dashboards has a page for them, and
alerting names them in its actions.

The plugin keeps the configurations in a hidden index, and the passwords of mail servers in OpenSearch's keystore.

## Decision

**The API is the plugin's.** Paths, bodies, answers, statuses and texts were taken from OpenSearch 3.10.1, by sending the
same requests to it. The types are `slack`, `chime`, `microsoft_teams`, `webhook`, `email`, `smtp_account` and
`email_group`. `sns` and `ses_account` are refused like an unknown type (406): they need the signing of Amazon's APIs, and
`features` does not list them, so Dashboards does not offer them.

**The logic is a crate of its own,** `edgewit-notifications`: it parses and lists configurations, writes messages, and
speaks SMTP over any stream. It opens no connection and reads no file, so its tests need neither. The server crate has
the routes, the file and the sockets.

**Channels are in a file, not in an index.** `_notifications/channels.json` is part of the cluster's metadata, like
ISM policies: every node has it, a change goes through the cluster manager, and a new manager goes on with it. A webhook's
address is a secret to whoever knows it. In an index, `all_access` on `*` or a search by a broad pattern would show it;
in the file, only `cluster:admin/opensearch/notifications/configs/get` does, and only the process's user can read the
directory. With encryption on disk (ADR 0160) it is encrypted.

**The password of a mail server is configured on the node.** `notifications.email.<name>` holds `host`, `username` and
`password` or `password_file` for the `smtp_account` named `<name>`, as OpenSearch's keystore does. It is in no answer, no
log and not in the cluster state. Every node needs it, because any node may send.

**Only the configured `host` gets the password.** The `smtp_account` comes from the API. With the name alone, as in
OpenSearch, whoever may write channels could make an account of that name with a server of their own, and read the
password there. A mail server with another `host` than the login's is not used at all, and the message says why.

**What a node connects to.** Whoever may write channels can make a node open connections. So:

- `notifications.host_deny_list` names hosts, addresses and networks nothing is sent to. OpenSearch has the same list.
- Addresses on the link (`169.254.0.0/16`, `fe80::/10`) are always denied. A cloud hands out its machines' credentials
  there.
- The name is resolved once, its addresses are checked, and the checked address is the one that is used, so a name
  cannot point elsewhere in between. An IPv4 address written as IPv6 is checked as IPv4, and `0.0.0.0` and `::`, which
  lead to the machine itself, as `127.0.0.1` and `::1`.
- No redirect is followed.
- An answer's body is never shown. OpenSearch puts it in `status_text`, which would let a channel read internal pages;
  Edgewit shows the status's name (`OK`).
- `Host`, `Content-Length` and the other headers of the connection itself cannot be set by a channel.

TLS trusts the system's authorities and, besides them, those of `notifications.ca_file`: a company's mail server and Slack
are often used together. The authorities are read when the first encrypted connection needs them, so a node without
channels does not spend memory on them.

**Mail is written so that it cannot be bent.** Titles with other characters than printable ASCII are encoded words
(RFC 2047) and the text is base64, so neither can add a header or end the mail. Each address gets a mail of its own, so
no recipient sees the others, and one that is refused does not stop the rest. After `STARTTLS`, whatever the server
sent before the handshake ends the session.

## Differences from OpenSearch

- An unknown `method` of a webhook is refused when it is saved. OpenSearch saves it and fails on every message.
- Microsoft Teams gets `"type": "message"` around the card. Without it, today's Workflows webhooks answer 202 and show
  nothing.
- `query` and `text_query` look for words; they are not Lucene queries.
- The login of a mail server needs its `host`.
- All channels together have at most 10 MiB, because each message reads them.
- A message has 60 seconds, all its mails together. A connection has 5.
- There is no proxy setting.

## Alternatives

- **A mail library.** `lettre` brings its own TLS setup, connection pool and address parser. What Edgewit needs of SMTP is
  one small module that can be tested against an in-memory stream.
- **Only webhooks,** with a bridge for the rest. Email is what most small sites have, and what they ask for first.
