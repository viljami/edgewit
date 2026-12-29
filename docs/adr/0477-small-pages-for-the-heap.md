# 0477: Small pages for the heap

- Date: 2026-12-29
- Changes: [ADR 0029](0029-allocator.md), [ADR 0131](0131-indexing-pressure-in-a-cluster.md), [ADR 0473](0473-what-a-search-does-once.md)

## Context

The heap at rest grew from 11 MB in 3.43 to 32 MB in 33.0. ADR 0473 took 12 MB of that away. Of the 20 MB left, only 9 MB were in use:
mimalloc asks Linux for transparent huge pages, so the first byte in each 2 MB takes all of them. On a kernel with 16K pages, as on a Raspberry Pi 5,
such a page is 32 MB.

## Decision

- **The image sets `MIMALLOC_ALLOW_THP=0`.** The process then gets pages of the kernel's own size. Whoever has the memory and wants the
  speed sets it to `1`. The binary alone keeps mimalloc's default, as with `MIMALLOC_PURGE_DELAY`.
- **A server's routes are parted from their documentation one by one** while they are made. ADR 0473 emptied the documentation, but
  its 800 empty places still took 3 MB.

## Measured

Optimized build on x86 with 4K pages, `MIMALLOC_PURGE_DELAY=10`, one million log lines, one client:

| | 2 MB pages | small pages |
|---|---:|---:|
| heap at rest | 18 MB | 6 MB |
| heap after the load | 156 MB | 97 MB |
| heap after 21 searches, 75 times each, on a node just started | 74 MB | 16 MB |
| peak during the load (with mapped files) | 353 MB | 269 MB |
| time of the load, best of two | 19.6 s | 19.9 s |
| time of the 21 searches (geometric mean) | 1 | 1.05 |

The 5% are 0.1 ms or less in most of the searches. Those that take over 5 ms are as fast. A longer purge delay (100 ms, 1 s) changed nothing beyond the noise.

## Consequences

- A device with little memory has more left for the page cache, which holds the indices.
- Large heaps, such as those of big aggregations, miss the processor's address cache more often. None of the 21 searches showed it.
