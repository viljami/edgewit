# Allocators (M16, ADR 0029)

The same Edgewit 2.7.0 release build, linked with each allocator, loading the first 1,000,000 http_logs documents
(`documents-181998`) and then running the comparison's searches and mixed load:

```sh
edgewit-bench compare --data documents-181998.json --docs 1000000 --opensearch none \
  --edgewit http://localhost:9290 --edgewit-container ew-<allocator> --load 1,4,16 --load-seconds 20
```

Each build ran in Docker with 2 CPUs and 2 GiB on a 4-core amd64 cloud container (Ubuntu 24.04, glibc 2.39). Every
allocator ran twice, the second round in reverse order; the tables give the mean of the two. "RSS" is the
container's cgroup memory (anonymous plus mapped files) after ingest and after the searches; "peak" is the process's
`VmHWM`.

## Ingest and memory

| allocator | docs/s | RSS after ingest MiB | RSS after searches MiB | peak MiB |
|---|---:|---:|---:|---:|
| glibc 2.39 (the system allocator until now) | 27,416 | 315 | 414 | 422 |
| glibc with `MALLOC_ARENA_MAX=2` | 14,770 | 162 | 178 | 186 |
| **mimalloc 3.3** | **52,551** | 252 | 322 | 369 |
| mimalloc 2.2 | 51,680 | 223 | 322 | 385 |
| rpmalloc 1.4 | 50,686 | 550 | 769 | 771 |

## Mixed load (every search, round-robin)

| allocator | 1 client req/s | 4 clients req/s | 16 clients req/s | 16 clients p50 ms | 16 clients p99 ms |
|---|---:|---:|---:|---:|---:|
| glibc | 211 | 468 | 474 | 7.58 | 210 |
| glibc, 2 arenas | 184 | 339 | 343 | 20.66 | 299 |
| **mimalloc 3.3** | **235** | **504** | **525** | **6.27** | **200** |
| mimalloc 2.2 | 229 | 476 | 523 | 6.27 | 197 |
| rpmalloc | 213 | 499 | 500 | 6.91 | 205 |

Single-client search latencies moved by less than the run-to-run noise for every allocator; the gain shows under
load, where many threads allocate at once.

## Large pages (arm64)

Every candidate was cross-built for `aarch64-unknown-linux-gnu` and run in QEMU (`virt`, 4 vCPUs, 4 GiB) on
Ubuntu's 64K-page kernel (`6.8.0-155-generic-64k`) and on a 16K-page kernel (the Raspberry Pi 5's page size,
`linux-source-6.8.0` with `CONFIG_ARM64_16K_PAGES`). Each loaded 60,000 documents in three `_bulk` requests, ran
five searches with aggregations and a sort, and counted. Peak memory is `VmHWM` under emulation, so compare it only
within a column.

| allocator | 64K pages | peak MiB | 16K pages | peak MiB |
|---|---|---:|---|---:|
| glibc | works | 288 | works | 428 |
| mimalloc 3.3 | works | 179 | works | 228 |
| mimalloc 2.2 | works | 588 | works | 466 |
| rpmalloc 1.4 | works | 305 | works | 271 |
| snmalloc 0.7 (control) | ran | 190 | ran | 193 |

snmalloc compiles a 4K page size in on arm64; it ran this workload, but a test cannot show that every code path
copes with larger pages, so it was not a candidate (ADR 0029).
