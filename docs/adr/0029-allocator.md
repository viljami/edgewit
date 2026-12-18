# 0029. mimalloc as the global allocator

Status: accepted. Spec C1, §9 M16. Measurements: `bench/compare/results/2026-12-18-allocators.md`.

## Context

Edgewit used the C library's allocator: glibc's `malloc` in the image. jemalloc is banned (C1), because a jemalloc
built for 4K pages crashes on the 16K-page kernels of the Raspberry Pi 5. M16 asks whether a platform-agnostic
allocator beats the system one under tokio's many threads, on amd64 and arm64.

The hard requirement is portability. One image per architecture has to run unchanged on any kernel of that
architecture: 4K pages on amd64 and most arm64 boards, 16K pages on the Raspberry Pi 5, 64K pages on some arm64
servers. An allocator that needs the kernel, its page size or a build flag adjusted for the Pi is out, however fast
it is. That makes the deciding question how each allocator learns the page size:

| allocator | page size | candidate |
|---|---|---|
| glibc | `getpagesize()` at runtime | yes (the baseline) |
| mimalloc 2 and 3 | `sysconf(_SC_PAGESIZE)` at runtime (`prim/unix/prim.c`) | yes |
| rpmalloc | `sysconf(_SC_PAGESIZE)` at runtime | yes |
| snmalloc | a compile-time constant, 4K on arm64 unless `SNMALLOC_PAGESIZE` is set (`pal_posix.h`, `aal_arm.h`) | no: the jemalloc class of problem |
| jemalloc | a compile-time constant (`--with-lg-page`) | no (C1) |

Edgewit's searches and catalog changes already run on tokio's blocking pool (`indices::blocking`), and tantivy
allocates from those threads, while `_bulk` parsing allocates on the runtime's workers. So allocation happens on
many threads at once, which is where general-purpose allocators differ.

## Measurements

The same 2.7.0 release build was linked with each candidate and run twice on amd64 with the comparison benchmark
(1,000,000 http_logs documents, the 21 searches, mixed load at 1, 4 and 16 clients, Docker with 2 CPUs and 2 GiB).
Means of the two runs:

| allocator | ingest docs/s | RSS after searches MiB | peak MiB | 16 clients req/s |
|---|---:|---:|---:|---:|
| glibc | 27,416 | 414 | 422 | 474 |
| glibc, `MALLOC_ARENA_MAX=2` | 14,770 | 178 | 186 | 343 |
| mimalloc 3.3 | 52,551 | 322 | 369 | 525 |
| mimalloc 2.2 | 51,680 | 322 | 385 | 523 |
| rpmalloc 1.4 | 50,686 | 769 | 771 | 500 |

Every candidate was also cross-built for arm64 and run under QEMU on Ubuntu's 64K-page kernel and on a 16K-page
kernel built from Ubuntu's 6.8 source with `CONFIG_ARM64_16K_PAGES` (the Pi 5's page size), loading 60,000 documents
and searching them. glibc, both mimallocs and rpmalloc ran correctly on both. mimalloc 3 had the lowest peak among
the candidates on both (179 MiB on 64K pages and 228 MiB on 16K, against glibc's 288 and 428), while mimalloc 2's
grew to 588 and 466 MiB. snmalloc ran this workload too, but its page size is compiled in, so a passing test does not
show that every code path copes with larger pages: it was a control, not a candidate.

## Decision

- **mimalloc 3 is the global allocator** (`#[global_allocator]` in `main.rs`, the `mimalloc` crate with its default
  version). It nearly doubles `_bulk` throughput, serves about 10% more searches per second at 16 clients with a
  lower p99, and holds less memory than glibc on amd64 and on 64K pages. It reads the page size at runtime, so the
  same build runs on 4K, 16K and 64K kernels, and it needs only the C compiler the Rust build image already has.
  It is MIT-licensed.
- **Not mimalloc 2:** as fast on amd64, but its memory grows on large pages, the opposite of what a Pi needs.
- **Not rpmalloc:** as fast, but it keeps almost twice glibc's memory.
- **Not glibc with fewer arenas:** half the memory, but half the ingest speed and 28% fewer searches.
- **No custom tokio scheduler, and no allocator of our own.** At 16 clients a search costs about 3.8 ms of CPU
  (525 requests per second on 2 CPUs), nearly all of it in tantivy on the blocking pool. A tokio task switch costs
  well under a microsecond, so even a dozen per request is below 0.3% of the request: a faster scheduler cannot buy a
  measurable gain. An allocator of our own would have to beat mimalloc, which took years to build and which we now
  get for one line. Neither is worth a repository; if a later profile shows allocation again, fewer allocations in
  the `_bulk` path is the lever, not another allocator.

## Consequences

- C1 now reads "no allocator that fixes the page size at build time"; jemalloc stays banned in `deny.toml`. The
  human-owned rule files (`CLAUDE.md`, the `deny.toml` reason text) still say "use the system allocator" and need
  the maintainer's update.
- The binary grows by mimalloc's code: about 200 KiB on amd64.
- `MIMALLOC_*` environment variables (such as `MIMALLOC_PURGE_DELAY`) tune it at runtime without a rebuild; Edgewit
  sets none.
- Memory per document should be re-measured in the §8a chart on the next `main` push.
