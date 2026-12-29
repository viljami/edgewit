---
title: Notifications
description: Send messages from Edgewit to Slack, Microsoft Teams, Amazon Chime, a webhook or email, with the API of OpenSearch's notifications plugin.
---

A notification channel (10.0.0) is somewhere Edgewit can send a message: a Slack or Teams channel, a webhook, or a list of
mail addresses. The API is that of OpenSearch's notifications plugin, so its requests work. [Alerting](../alerting/) sends its messages through channels.

## Make a channel and test it

```sh
curl -X POST localhost:9200/_plugins/_notifications/configs -H 'Content-Type: application/json' -d '{
  "config_id": "ops-slack",
  "config": {
    "name": "Operations",
    "config_type": "slack",
    "slack": {"url": "https://hooks.slack.com/services/…"}
  }
}'

curl -X POST localhost:9200/_plugins/_notifications/feature/test/ops-slack
```

The second request sends a test message. If it does not arrive, the answer says why.

| `config_type` | What it needs |
|---|---|
| `slack`, `chime`, `microsoft_teams` | `url`: the address the service gave you for incoming messages |
| `webhook` | `url`; optional `method` (`POST`, `PUT` or `PATCH`) and `header_params`. The message is the body |
| `email` | `email_account_id` and `recipient_list` or `email_group_id_list` |
| `smtp_account` | `host`, `port`, `method` (`ssl`, `start_tls` or `none`) and `from_address` of a mail server |
| `email_group` | `recipient_list`: addresses that several channels share |

Set `"is_enabled": false` to silence a channel without losing it.

## Send a message of your own

A script or a deployment can use the same channels (33.0.0):

```sh
curl -X POST localhost:9200/_plugins/_notifications/feature/send/ops-slack -H 'Content-Type: application/json' -d '{
  "event_source": {"title": "Deploy finished", "reference_id": "deploy-42", "severity": "info", "tags": ["shop"]},
  "channel_message": {"text_description": "Version 7 of the shop is live."}
}'
```

`title`, `reference_id` and `text_description` are required. The channel gets the title and the text; a webhook only the text. A title has one line of at
most 99 characters, a text at most 16,384: [two settings](../alerting/#limits) change that. HTML and files are refused.

## Send email

Make the mail server first, then a channel that uses it:

```sh
curl -X POST localhost:9200/_plugins/_notifications/configs -H 'Content-Type: application/json' -d '{
  "config_id": "mail-server",
  "config": {
    "name": "mail",
    "config_type": "smtp_account",
    "smtp_account": {"host": "smtp.example.com", "port": 587, "method": "start_tls", "from_address": "edgewit@example.com"}
  }
}'

curl -X POST localhost:9200/_plugins/_notifications/configs -H 'Content-Type: application/json' -d '{
  "config_id": "ops-mail",
  "config": {
    "name": "Operations by mail",
    "config_type": "email",
    "email": {"email_account_id": "mail-server", "recipient_list": [{"recipient": "ops@example.com"}]}
  }
}'
```

The password does not go through the API. Give it to every node, under the `name` of the mail server:

```toml
[notifications.email.mail]
host = "smtp.example.com"
username = "edgewit"
password_file = "/run/secrets/smtp"
```

As variables, the name is in capitals: `EDGEWIT_NOTIFICATIONS__EMAIL__MAIL__HOST`, `…__USERNAME` and `…__PASSWORD_FILE`,
or `…__PASSWORD`.

Only the `host` you name here gets the password. If somebody changes the mail server through the API to another host,
mails fail with a message that says so, and the password stays with you. With `method: none`, the password and the mails
travel unencrypted.

## Decide where messages may go

Whoever may write channels chooses where a node connects to. Two things limit that:

- **Your list.** `notifications.host_deny_list` names hosts, addresses and networks that get nothing:
  `EDGEWIT_NOTIFICATIONS__HOST_DENY_LIST=10.0.0.0/8,db.example.com`. Whoever may change cluster settings can deny more while Edgewit runs, with
  `opensearch.notifications.core.http.host_deny_list` ([all settings](../alerting/#limits), 28.2.0).
- **Always denied:** the addresses `169.254.0.0/16` and `fe80::/10`, where clouds hand out the credentials of their
  machines.

Everything else, private networks included, is allowed by default, as in OpenSearch. A user who may write channels can
therefore make a node connect to an internal service. On a node that untrusted users can reach, deny your internal
ranges (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `127.0.0.0/8` and any host that should stay private) so a
channel cannot be turned into a request against them.

Edgewit follows no redirects and never shows what a server answered, only its status.

If your mail server's certificate is signed by an authority of your own, name its PEM file in `notifications.ca_file`. It
is trusted besides the system's authorities.

## Who may do what

| Permission | Lets a user |
|---|---|
| `cluster:admin/opensearch/notifications/configs/*` | Read and change channels, their secret addresses included |
| `cluster:admin/opensearch/notifications/channels/get` | See the channels' names |
| `cluster:admin/opensearch/notifications/channel/send` | Send a message of their own (33.0.0) |
| `cluster:admin/opensearch/notifications/test_notification` | Send a test message (`…/test_message` before 29.0.0) |
| `cluster:admin/opensearch/notifications/features` | See which types there are |

To let each team use only its own channels, [keep teams apart](../users-and-roles/#keep-teams-apart) (28.5.0).

## Limits

- Amazon SNS and SES are not supported.
- A channel's address is stored in the clear, unless [encryption on disk](../encryption/) is on. Only the user Edgewit runs
  as can read the file.
- A message has 60 seconds to arrive, and is not sent again.
- All channels together have at most 10 MiB.
