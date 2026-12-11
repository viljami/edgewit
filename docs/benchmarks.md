# Benchmarks

## Memory (spec §8a)

Memory used against documents inserted with `_bulk`, on the release image. RSS is read from the container's own
cgroup (anonymous plus mapped file memory, without the page cache); disk is `du -sb` of the data directory. Method and
dataset: [ADR 0007](adr/0007-bulk-streaming-and-batches.md). The raw numbers are in
[`bench/memory.csv`](../bench/memory.csv).

To run it (needs Docker and an image, here `edgewit:local`):

```sh
cargo run --release -p edgewit-bench -- run --image edgewit:local --csv bench/memory.csv
cargo run --release -p edgewit-bench -- chart bench/memory.csv
```

`run` replaces only its own architecture's rows, so running it on amd64 and arm64 fills both charts.

These numbers were measured on a 4-core amd64 cloud container with the default `writer_memory_mb` (50). The arm64
chart appears once the benchmark runs on an arm64 machine or in CI. Idle RSS after the last commit, at 1M documents:
335 MiB on amd64. There is no gate yet: targets come in M9.

### amd64

```mermaid
xychart-beta
    title "Edgewit RSS by documents inserted (amd64)"
    x-axis "documents (thousands)" [100, 200, 300, 400, 500, 600, 700, 800, 900, 1000]
    y-axis "RSS (MiB)" 0 --> 350
    line [237, 256, 260, 282, 287, 307, 307, 317, 335, 335]
```

| documents | RSS (MiB) | disk (MiB) |
|---:|---:|---:|
| 100000 | 237 | 8 |
| 200000 | 256 | 18 |
| 300000 | 260 | 18 |
| 400000 | 282 | 26 |
| 500000 | 287 | 34 |
| 600000 | 307 | 32 |
| 700000 | 307 | 41 |
| 800000 | 317 | 50 |
| 900000 | 335 | 48 |
| 1000000 | 335 | 57 |

