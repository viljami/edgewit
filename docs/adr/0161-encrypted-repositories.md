# 0161. A second key encrypts snapshot repositories

Status: accepted. Spec §6 (`encryption.repository_key_file`). Builds on ADR 0160 (encryption on disk), ADR 0064 (chunks named by
their hash), ADR 0068 (a repository's files), ADR 0142 (remote-backed storage) and ADR 0143 (searchable snapshots).

## Context

A device whose disk is encrypted still sends its documents somewhere: snapshots, and with remote-backed storage every write, go
to a bucket or a shared directory that others can read. OpenSearch can encrypt an S3 repository with keys from a cloud key service
(`crypto_settings`, with a plugin). An edge device often has no such service, and a self-hosted object store no encryption.

A snapshot must be restorable on another device, because the first one may be gone. Its key therefore cannot be the device's own.

## Decision

- **One more setting, `encryption.repository_key_file`,** in the same format as `encryption.key_file`. Every node of a cluster, and
  every device that is to restore, gets the same file. Each of the two settings works without the other.
- **It encrypts every repository of the node,** in the store that ADR 0068 puts in front of the files. Snapshots, remote-backed
  shards and the segments of searchable snapshots get it without knowing, for every type of repository.
- **The key file holds the key itself,** not one that encrypts another key in the repository. Nothing is lost with a file in the
  bucket, and two nodes that write first at once cannot make two keys. Each object says by an id which key it needs, and has its
  own key and the format of ADR 0160.
- **Chunks are named by an HMAC of their content.** Their SHA-256 would tell a reader of the bucket whether a chunk holds
  documents they can guess. Snapshots still share chunks.
- **Once encrypted, a repository takes nothing plain.** The first write leaves `_encryption.json` with the key's id, and a node
  without the key, or with another one, refuses to write. Otherwise one forgotten node would put its shards there readable.
- **A repository with snapshots goes on.** The old ones stay readable and restorable, and plain. The next snapshot writes all its
  chunks again, encrypted.

## Consequences

- **Without the key file a snapshot is lost.** Keep it with the other secrets, not on the devices alone.
- Names stay readable: snapshots and indices are part of the keys. So do sizes and times.
- Encryption hides content. It does not prove who wrote an object: whoever can write to the bucket can put a plain object there,
  or an old one back.
- One key for a fleet means that a stolen device's key opens every snapshot it can reach. Give each site its own key and
  bucket path, and each device credentials for its own path only.
- `crypto_settings` in a repository's body is not read: the key is a setting of the node.
- A release before vNEXT cannot read such a repository.
