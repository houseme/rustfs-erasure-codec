# Batched XOR in the Leopard GF16 formal derivative

On AArch64 with `std`, the GF16 decoder XORs each pair of adjacent complete
lane groups as one contiguous region. The split order stays the same, so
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
