---
title: Encryption on disk
description: Encrypt indices, the write-ahead log and users with one key file, so a stolen device shows nothing.
---

A device in the field can be stolen, and its disk or SD card read somewhere else. Give Edgewit a key file (since 7.14.0), and
everything it writes to its data directory is encrypted: documents, index names, the write-ahead log, users, templates and
pipelines.

## Turn it on

Make a key of 32 random bytes. Keep a copy somewhere safe: **without the key, the data is lost.**

```sh
openssl rand -hex 32 > edgewit.key
chmod 600 edgewit.key
```

Name the file in `encryption.key_file`, or in a variable:

```yaml title="compose.yaml"
services:
  edgewit:
    image: ghcr.io/viljami/edgewit:latest
    environment:
      - EDGEWIT_ENCRYPTION__KEY_FILE=/run/secrets/edgewit_key
    volumes:
      - edgewit-data:/data
    secrets:
      - edgewit_key

secrets:
  edgewit_key:
    file: ./edgewit.key

volumes:
  edgewit-data:
```

The file must be readable by the user Edgewit runs as. At the start the log says:

```
INFO edgewit_core::vault: /data is encrypted with AES-256-GCM
```

**A node that has data** encrypts it at its first start with a key, before it listens. That takes as long as copying the
data, and as much free space as the largest file. A start that is stopped goes on at the next. The old, readable files are
deleted, but flash memory keeps deleted blocks for a while: for data that must not be found there, start with an empty disk and
[restore a snapshot](../backups/).

**In a cluster** each node has its own setting, and they may differ. Turn it on one node at a time, as in
[an upgrade](../upgrading-a-cluster/). What nodes send each other is encrypted by `transport.tls.*`.

## Where to keep the key

The key must not be on the disk it protects. Edgewit refuses a key file inside the data directory, but it cannot tell whether
the file is on the same SD card. Edgewit reads the file once, at the start, so it can be gone afterwards.

- **A TPM.** The key only opens on this device, with this disk. systemd (250 or later) does it:

  ```sh
  systemd-creds encrypt --with-key=tpm2 --name=edgewit-key edgewit.key /etc/edgewit/edgewit-key.cred
  shred -u edgewit.key    # after you saved a copy elsewhere
  ```

  ```ini title="edgewit.service"
  [Service]
  LoadCredentialEncrypted=edgewit-key:/etc/edgewit/edgewit-key.cred
  Environment=EDGEWIT_ENCRYPTION__KEY_FILE=%d/edgewit-key
  ```

  This protects a disk taken out of the device. A thief who takes the whole device and can start it gets a running Edgewit,
  behind its users and passwords.
- **The network.** Fetch the key at boot into memory (`/run`), from a server that stops answering when a device is reported
  stolen. This protects the whole device.
- **A USB stick** that is in the device only while it starts.

A Raspberry Pi has no TPM of its own.

## What is protected, and what is not

| | |
|---|---|
| Encrypted | everything in `data_dir`, but for what follows |
| Readable | the node's id and version (`node.json`), the sizes and times of files, `geoip` databases, and files you put in `data_dir` yourself, such as certificates |
| Not yet encrypted | [snapshots](../backups/), and indices kept in [object storage](../clustering/). Use a bucket with encryption, or an encrypted disk |
| Not protected | a running device: whoever is root there can read Edgewit's memory. Turn swap off, or encrypt it |

Each file is encrypted with AES-256-GCM, or with ChaCha20-Poly1305 on processors without AES instructions, such as the
Raspberry Pi 4's. A changed or cut file is an error, never wrong data.

`encryption.json` in the data directory holds the data key, encrypted with yours. Without that file the data is lost too, so
copy it with the rest when you copy a data directory.

## What it costs

Measured with 200,000 log lines (48 MB on disk) on a 4-core x86-64 virtual machine with AES instructions:

| | Plain | Encrypted |
|---|---|---|
| Bulk indexing | 41,000 documents a second | 40,000 to 47,000, no difference beyond the noise |
| One write, acknowledged | 0.30 ms | 0.31 ms |
| Median search: words | 0.6 ms | 0.7 ms |
| Median search: aggregation | 3.7 ms | 3.7 ms |
| Memory after a start | 13 MB | 13 MB |
| Memory after 600 searches | 27 MB | 66 MB |
| Disk | 47.6 MB | 47.8 MB |

The extra memory is what was decrypted: up to 64 MB of index data is kept for the next search, for the whole node. Without
encryption the operating system keeps it instead. Plan for 64 MB more on a small device. A processor without AES
instructions was not measured.

## When it does not start

| Message | What to do |
|---|---|
| `… is encrypted: set encryption.key_file to the file with its key` | The setting is missing, or the variable did not reach the process |
| `encryption.key_file does not hold the key this data was encrypted with` | It is another key. Nothing was changed |
| `… must hold 32 random bytes …` | The file holds something else, such as a password. Make a key as above |
| `… must be outside data_dir …` | Move the key file off the data directory, and off its disk |
| `… encryption.json, which holds its key, is missing` | Put the file back from a copy of the data directory |
