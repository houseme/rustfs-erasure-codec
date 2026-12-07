# Batched XOR in the Leopard GF16 formal derivative

On AArch64, the GF16 decoder XORs each pair of adjacent complete lane groups
as one contiguous region in `std` and `no_std` builds. The split order stays the same, so
each group observes all prior XORs. A short final chunk still XORs individual
lanes, preserving the unused part of the workspace. The same chunk routine
serves both serial and parallel recovery.

For a 16,384-lane transform with full lanes, grouping reduces the number of
XOR operations on slices from 114,688 lane pairs to 16,383 group pairs. The
total XOR byte count stays the same. The grouped path borrows both slices
from the existing workspace without allocating.

## Measurements

Native macOS ARM64 release builds used Rust 1.100.1, `std` and
`simd-accel`, one worker, and baseline `839dc3f0`. Each A1/B1/B2/A2
process warmed up for 0.8 seconds and timed calls for at least 1.4 seconds.
Runs were sequential without CPU pinning. Accepted measurements had
at most 3.07% same-side drift against a 5% threshold.

Each recovery case used retained `ShardSlot` buffers, a warm plan, one
missing data shard and one missing parity shard, and requested only the
data shard. The harness checked restored bytes and encoded parity.
Times are mean microseconds per operation. The change compares the means
of the two B observations and the two A observations.

| Workload | A1 µs | B1 µs | B2 µs | A2 µs | Change |
| --- | ---: | ---: | ---: | ---: | ---: |
| 10+4 recovery, 64 B | 1.693 | 1.666 | 1.671 | 1.694 | −1.48% |
| 16+8 recovery, 64 B | 3.477 | 3.417 | 3.360 | 3.390 | −1.31% |
| 8,190+4 recovery, 64 B | 2226.878 | 2177.681 | 2126.140 | 2238.674 | −3.62% |
| 10+4 recovery, 64 KiB | 223.880 | 222.460 | 216.872 | 217.014 | −0.35% |
| 16+8 recovery, 64 KiB + 64 B | 471.798 | 466.984 | 461.679 | 462.447 | −0.60% |
| 16+8 recovery, 1 MiB | 7538.464 | 7484.811 | 7582.075 | 7339.905 | +1.27% |
| 16+8 encode, 64 B | 2.008 | 1.902 | 1.958 | 2.040 | −4.64% |

Repeated runs for 16+8 encode, 1 MiB exceeded the drift limit and are excluded.

## Compatibility

The derivative oracle starts with nonzero workspace contents and compares
every lane against the ordered scalar implementation at multiple transform
sizes. It includes both full lanes and short chunks and checks the unused
suffixes of partial lanes.

## Grouped XOR in no_std builds

The AArch64 `no_std` build reuses the complete-lane path. It
borrows the two adjacent regions from the existing GF16 workspace.
A tail that occupies only part of each allocated lane uses the
per-lane path.

The paired macOS ARM64 probe compared `d7c5ee5a` against the candidate
using Rust 1.100.1, release settings, `simd-accel`, and one worker.
It alternated ABBA and BAAB batches, and both variants verified
the recovered bytes. All rows passed the 5% same-side drift gate.
Times are mean microseconds per recovery.

| `no_std` recovery | Baseline µs | Candidate µs | Elapsed change |
| --- | ---: | ---: | ---: |
| 10+4, 64 B, one missing data shard | 0.693 | 0.656 | −5.35% |
| 16+8, 64 B | 1.383 | 1.298 | −6.14% |
| 16+8, 8 KiB | 49.066 | 48.829 | −0.48% |
| 1,016+8, 64 B, two requested shards | 56.884 | 50.960 | −10.41% |
| 4,092+4, 64 B, cold, one missing data shard | 251.188 | 226.906 | −9.67% |
| 16,378+8, 64 B, cold, two requested shards | 1793.290 | 1582.591 | −11.75% |
| 16+8, 1 MiB | 6224.183 | 6251.031 | +0.43% |
| 15+7, 64 KiB + 64 B | 400.735 | 402.289 | +0.39% |

The cold cases rotated 64 erasure patterns. The two-output cases
also marked one parity shard missing. In the paired `std` controls,
the 16+8, 64 B recovery changed by +1.90% and the 16+8, 1 MiB recovery
changed by −0.15%.

The separate-executable probe built both variants from the same source and
target paths. The following measurements passed the same 5% drift gate.

| Recovery, separate executables | Baseline µs | Candidate µs | Elapsed change |
| --- | ---: | ---: | ---: |
| `no_std` 16+8, 64 B | 1.401 | 1.317 | −5.99% |
| `no_std` 16,378+8 cold, 64 B, repeat 1 | 1844.636 | 1620.753 | −12.14% |
| `no_std` 16,378+8 cold, 64 B, repeat 2 | 1872.435 | 1628.475 | −13.03% |
| `std` 16+8, 64 B, repeat 1 | 1.154 | 1.146 | −0.73% |
| `std` 16+8, 64 B, repeat 2 | 1.124 | 1.145 | +1.86% |

The first independent wide and `std` runs exceeded the drift limit.
The derivative oracle also runs in AArch64 `no_std` builds, comparing
complete lanes and partial lanes with the ordered per-lane approach.
