# 0162. Changing a key, and turning encryption off

Status: accepted. Spec §6 (`encryption.*`). Builds on ADR 0160 (encryption on disk) and ADR 0161 (encrypted repositories).

## Context

A key is changed when someone leaves, when a copy of it may have leaked, or because a policy says so. A person who tries encryption
must also be able to go back. Neither may need the documents to be indexed again, or room for a second copy of them.

## Decision

- **`encryption.old_key_file`** beside a new `encryption.key_file` changes the key of `data_dir` at the start: the data keys in
  `encryption.json` are encrypted with the new one, in one small file replaced whole. Afterwards the setting does nothing and can
  go.
- **A change adds a data key,** and files written from then on use it. Someone who has the old key and an old copy of
  `encryption.json` cannot read what is written later. The files that are there keep their key until a merge replaces them.
- **`encryption.repository_read_key_file`** names a second key that opens what repositories hold, and writes nothing. A snapshot
  keeps its key, because rewriting a bucket is slow and may cost money. The old key goes once the last snapshot that needs it does.
  In a cluster every node first gets the new key as the one that reads, then both change places, so no node meets an object it
  cannot open.
- **`encryption.decrypt: true`** decrypts `data_dir` at the start, file by file, and removes `encryption.json` last. A start that
  was stopped goes on at the next; without the setting the next start encrypts again. It needs as much free space as the largest
  file, as encrypting does.

An API that changes a key while the node runs was left out: the key would travel through HTTP, and a restart is one command.

## Consequences

- To make a leaked key worthless for old files too, restore a snapshot into an empty `data_dir` with a new key.
- A release before 8.2.0 stays unable to read `data_dir` until it is decrypted, and refuses its version after that (ADR 0134).
