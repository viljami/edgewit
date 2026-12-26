---
title: Encryption on disk
description: Encrypt indices, the write-ahead log, users and snapshots with key files, so a stolen device or a leaked bucket shows nothing.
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

**Keys of models, monitors and notification channels** that were there before the first start with a key stayed readable until they were
changed, in releases before 22.7.0. If you turned encryption on in such a release, save them again once.

**A link in the data directory,** such as `indices` that leads to a larger disk, is followed. Before 10.0.0, the first start with a
key left the files behind it readable, and their indices could not be searched any more. If that happened to you, start once with
[`encryption.decrypt`](#turn-it-off) on 10.0.0 or later, and then with the key alone. Do not decrypt such a node before 10.0.0:
earlier releases leave newer files behind the link encrypted and remove their key.

**In a cluster** each node has its own setting, and they may differ. Turn it on one node at a time, as in
[an upgrade](../upgrading-a-cluster/). What nodes send each other is encrypted by `transport.tls.*`.

## Encrypt snapshots

A snapshot leaves the device, so it has a key of its own (since 8.2.0). Make a second key as above and name it in
`encryption.repository_key_file`, or in `EDGEWIT_ENCRYPTION__REPOSITORY_KEY_FILE`. From then on everything Edgewit writes into
[snapshot repositories](../backups/) of any type is encrypted, and so are indices kept in
[object storage](../clustering/) and the files of searchable snapshots. The two keys work without each other.

- **To restore on another device,** give it the same key file and register the repository there. Keep a copy of the key away from
  the devices: without it the snapshots are lost.
- **In a cluster** every node needs the same file. A node without it cannot write into the encrypted repository, so nothing gets
  there readable by mistake.
- **A repository with snapshots** can be encrypted at any time. The old snapshots stay restorable, and stay readable to others
  until you delete them. The next snapshot is a full one.
- **For many devices,** use a key and a bucket path for each site. A stolen device's key opens the snapshots it can reach.

Anyone who can list the bucket still sees the names of snapshots and indices, and sizes and times.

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

## Change a key

**The key of the data directory** (since 8.2.0): make a new key file, name it in `encryption.key_file` and the one from before in
`encryption.old_key_file`, and restart the node. The log says `changed the key`. Then remove `encryption.old_key_file` and the
old file. This takes no longer than any other start, because only the small key in `encryption.json` is encrypted again.

What is written afterwards has a new data key as well. If the old key leaked together with a copy of the disk, the old files
in that copy stay readable. To replace them on the device too, start with an empty data directory and
[restore a snapshot](../backups/).

**The key of snapshots:** old snapshots keep the old key, so a node needs both for a while.

1. On every node, name the new key in `encryption.repository_read_key_file`, and restart it.
1. On every node, swap the two: the new key in `encryption.repository_key_file`, the old one in
   `encryption.repository_read_key_file`. The next snapshot is a full one with the new key.
1. When the last snapshot with the old key is deleted, remove `encryption.repository_read_key_file`. Indices kept in object
   storage need the old key until their segments are merged: keep it while you use them.

## Turn it off

Set `encryption.decrypt` to `true` beside `encryption.key_file` and restart the node (since 8.2.0). It decrypts every file before it
listens and needs as much free space as the largest one. The log says when it is done. Then remove both settings.

## What is protected, and what is not

| | |
|---|---|
| Encrypted | everything in `data_dir`, but for what follows |
| Readable | the node's id and version (`node.json`), the sizes and times of files, `geoip` databases, the files of [models inside Edgewit](../models-inside-edgewit/), and files you put in `data_dir` yourself, such as certificates |
| With a key of their own | [snapshots](#encrypt-snapshots), and indices kept in object storage |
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

A request to a repository says `the repository is encrypted: set encryption.repository_key_file` when this node has no key for
it, and `… with another key …` when it has a different one.
