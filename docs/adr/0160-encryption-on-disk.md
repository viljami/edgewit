# 0160. A key file encrypts everything in `data_dir`

Status: accepted. Spec §3 (durability), §6 (`encryption.key_file`). Builds on ADR 0006 (WAL and recovery), ADR 0100 (segment
replication), ADR 0134 (no downgrade) and ADR 0135 (damage inside the WAL).

## Context

An edge device can be stolen, sold or thrown away with its disk. Everything Edgewit stores was readable there: documents,
index names, password hashes, forwarding rules. OpenSearch has no encryption of its own; its answer is an encrypted file
system, and the request for one has been open since 2022 (opensearch-project/OpenSearch#3469). A small device often has an image
someone else made, where an encrypted file system is not a setting one can turn on.

What this protects against: someone who reads the disk while Edgewit does not run. What it does not: someone who is root on the
running device, and someone who changes the disk and gives it back.

## Decision

- **One setting, `encryption.key_file`,** names a file with 32 random bytes as text. With it, every file in `data_dir` is
  encrypted: indices, write-ahead log, catalog, users, Raft log, the cache of searchable snapshots. There is no setting per index: an index left out would be found
  only after the theft. The file is read once, at the start, so it may lie on a disk that is then taken away.
- **Two levels of keys.** The key file holds the master key, which only encrypts a random data key. The encrypted data key is in
  `data_dir/encryption.json`. A new master key then means one small file to write, not all data.
- **Every file has its own key,** derived (HKDF-SHA-256) from the data key and 32 random bytes in the file's header. Nonces are
  then plain counters that never repeat, however much is written.
- **Files are encrypted in chunks of 4 KiB,** each authenticated, so a search reads a part of a file without the rest. The
  position and the end of the file are in the nonce: a chunk moved, or a file cut, does not open. It costs 16 bytes a chunk, 0.4%.
- **The WAL is encrypted append by append.** One append is one frame, written and synced as before, so what is acknowledged does
  not change. The nonce counts up for a failed append too, because its bytes may still be on the flash. Damage before an
  acknowledged append is an error, as in a plain log.
- **AES-256-GCM where the processor has instructions for it, else ChaCha20-Poly1305** (a Raspberry Pi 4 has none). Each file says
  which. Both come from `ring`, which TLS uses already.
- **What is decrypted for a search is kept, up to 64 MiB for the node.** A plain index file is mapped into memory and costs
  nothing to read again.
- **One place knows which directory is encrypted** (`edgewit_core::vault`), and the three places that write files ask it:
  `atomic_file`, `wal` and the index directory. The alternative, a key handed to everything that keeps a file, is easy to forget
  in a new one, and that file would be readable without anyone noticing. A test checks every file that a node leaves behind.
- **Data that exists is encrypted at the first start with a key,** file by file, each replaced whole. Every file says whether it is
  encrypted, so a start that was stopped goes on at the next. A link that Edgewit writes through, such as from `indices` to a
  larger disk, is followed. Until it is done, the node does not listen.
- **Some files stay plain:** `node.json`, so an older release still reads the version and stops, `encryption.json`, snapshot
  repositories, which other nodes read, the databases of the `geoip` processor, the files of models (ADR 0342), and whatever else
  people keep at the top of `data_dir`, such as certificates: Edgewit seals only what it made, and names the rest in a warning.
- **Edgewit refuses to start** on encrypted data without the key or with another one, with a key file inside `data_dir`, and when
  `encryption.json` is gone. It never makes a new data key beside encrypted files.

## Consequences

- **Without the key file, or without `encryption.json`, the data is lost.** There is no way back in, by design.
- Files that were plain are deleted, not erased: flash keeps old blocks for a while. For a device whose disk already holds
  secrets, start with an empty disk and restore a snapshot.
- Names of index directories (random ids), file sizes and times stay visible.
- Term dictionaries are held in memory decrypted, where a plain index leaves them to the page cache. Memory can reach the swap
  device: turn swap off or encrypt it.
- In a cluster each node has its own keys, and nodes with and without encryption work together. What they send each other is
  protected by `transport.tls.*`, as before.
- A release before 7.14.0 cannot read the data (ADR 0134 already refuses it).
- Snapshots, and shards kept in a repository (ADR 0142), have a key of their own (ADR 0167). ADR 0168 changes keys and turns encryption off.
