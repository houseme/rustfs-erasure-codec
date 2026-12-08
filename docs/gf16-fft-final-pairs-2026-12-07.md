# Compact GF16 FFT plans

The GF16 forward FFT plan stores its final radix-2 stage as a pair count
in both `std` and `no_std` builds. Each coefficient is read from an even index in the shared
skew table. A partial last pair rounds up to include its padding lane.
When forward FFT pruning selects one output, the final stage visits its pair
directly.

## Cold allocation requests

The native ARM64 probe initialized the field tables before measuring the
first operation for each layout. It prepared the shard buffers outside the
measurement and checked the complete encoded parity or requested recovery
bytes afterward. Requested bytes sum the sizes passed to allocations and
reallocations.

| Operation | Baseline requests | Candidate requests | Baseline bytes | Candidate bytes |
| --- | ---: | ---: | ---: | ---: |
| 16+8 encoding, 64 B | 6 | 5 | 1,824 | 1,696 |
| 16,382+4 selective recovery, 64 B | 58 | 45 | 3,885,402 | 3,099,034 |

## Paired timing

Both revisions ran in the same process with one macOS ARM64 worker,
Rust 1.100.1 release builds, and `simd-accel`. The baseline source was
`dca0f1fc` with a temporary package version change to let Cargo link it
beside the candidate. Each revision reused its own shard buffers across rounds.
Each workload alternated ABBA and BAAB rounds. Elapsed time and Darwin
thread CPU time are means in microseconds per call. Rows with more than
5% same-side drift were excluded. Both wide rows use the same repeat.

The early `no_std` candidate increased wide recovery time by 5.42% and
5.90% in two drift-qualified runs. The initial implementation shipped
in `std` builds.

| Metric | Workload | A1 µs | B1 µs | B2 µs | A2 µs | Change |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| CPU | 16+8 encoding, 64 B | 1.048 | 1.045 | 1.049 | 1.052 | −0.33% |
| Elapsed | 16+8 encoding, 64 B | 1.049 | 1.046 | 1.050 | 1.054 | −0.35% |
| CPU | 16+7 encoding, 64 KiB + 64 B | 162.592 | 163.209 | 162.552 | 163.113 | +0.02% |
| Elapsed | 16+7 encoding, 64 KiB + 64 B | 163.159 | 163.739 | 163.299 | 163.793 | +0.03% |
| CPU | 16+8 encoding, 1 MiB | 2751.601 | 2747.639 | 2753.938 | 2756.161 | −0.11% |
| Elapsed | 16+8 encoding, 1 MiB | 2773.224 | 2766.796 | 2772.701 | 2778.164 | −0.21% |
| CPU | 16+8 recovery, 64 B | 3.892 | 3.864 | 3.827 | 3.854 | −0.70% |
| Elapsed | 16+8 recovery, 64 B | 3.923 | 3.898 | 3.857 | 3.888 | −0.71% |
| CPU | 15+7 recovery, 64 KiB + 64 B | 517.307 | 516.459 | 519.102 | 522.515 | −0.41% |
| Elapsed | 15+7 recovery, 64 KiB + 64 B | 518.726 | 518.446 | 523.652 | 524.298 | −0.09% |
| CPU | 16+8 recovery, 1 MiB | 9122.972 | 9225.765 | 9113.597 | 9078.463 | +0.76% |
| Elapsed | 16+8 recovery, 1 MiB | 9654.854 | 9836.944 | 9640.696 | 9477.998 | +1.80% |
| CPU | 16,382+4 recovery, 64 B | 4676.596 | 4664.505 | 4629.115 | 4670.023 | −0.57% |
| Elapsed | 16,382+4 recovery, 64 B | 4680.364 | 4669.223 | 4633.207 | 4675.843 | −0.57% |

## Narrower radix-4 plan entries

The `std` codec stores each scheduled radix-4 block’s first lane and stride
as 32-bit indexes. The decoder and encoder widen both indexes when they
address the workspace. A full-field plan has at most 65,536 lanes. The last
radix-4 block can start at lane 65,532, and the largest stride is 16,384.
On the 64-bit benchmark host, each entry shrank from 24 to 16 bytes.
The allocation budgets use the actual entry size when charging plan storage.
A 10-byte prototype took 3.04% longer on the qualified wide recovery run.
The measured 16-byte layout is the production configuration.

The baseline was `6aec68c0`. The ARM64 `std` allocation probe measured the
first operation of each layout with initialized field tables and preallocated
shard buffers. Requested bytes include allocation and reallocation requests.

| Cold operation | Baseline requests | Candidate requests | Baseline bytes | Candidate bytes |
| --- | ---: | ---: | ---: | ---: |
| 16+8 encoding, 64 B | 5 | 5 | 1,696 | 1,600 |
| 16,382+4 selective recovery, 64 B | 45 | 45 | 3,099,034 | 2,869,754 |

The paired ARM64 timing probe used the same Rust 1.100.1 release configuration
and ABBA/BAAB method as above. Recovery reused an erasure mask and requested
one data shard. Both probes checked the resulting shard bytes. Each reported
row passed the 5% drift gate on both sides.

| Metric | Workload | A1 µs | B1 µs | B2 µs | A2 µs | Change |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| CPU | 10+4 encoding, 64 B | 0.549 | 0.547 | 0.545 | 0.551 | −0.77% |
| Elapsed | 10+4 encoding, 64 B | 0.550 | 0.548 | 0.546 | 0.552 | −0.81% |
| CPU | 16+8 encoding, 64 B | 1.044 | 1.029 | 1.041 | 1.042 | −0.77% |
| Elapsed | 16+8 encoding, 64 B | 1.045 | 1.031 | 1.044 | 1.045 | −0.71% |
| CPU | 16+7 encoding, 64 KiB + 64 B | 162.154 | 162.120 | 162.843 | 162.620 | +0.06% |
| Elapsed | 16+7 encoding, 64 KiB + 64 B | 162.612 | 162.630 | 163.433 | 162.974 | +0.15% |
| CPU | 16+8 encoding, 1 MiB | 2610.263 | 2613.110 | 2618.763 | 2630.859 | −0.18% |
| Elapsed | 16+8 encoding, 1 MiB | 2614.317 | 2618.005 | 2623.478 | 2637.485 | −0.20% |
| CPU | 10+4 recovery, 64 B | 1.604 | 1.585 | 1.585 | 1.607 | −1.25% |
| Elapsed | 10+4 recovery, 64 B | 1.606 | 1.588 | 1.588 | 1.610 | −1.24% |
| CPU | 16+8 recovery, 64 B | 3.295 | 3.252 | 3.249 | 3.303 | −1.46% |
| Elapsed | 16+8 recovery, 64 B | 3.299 | 3.258 | 3.258 | 3.309 | −1.41% |
| CPU | 15+7 recovery, 64 KiB + 64 B | 468.050 | 468.463 | 467.646 | 466.090 | +0.21% |
| Elapsed | 15+7 recovery, 64 KiB + 64 B | 468.489 | 468.991 | 468.042 | 466.588 | +0.21% |
| CPU | 16+8 recovery, 1 MiB | 7344.520 | 7374.313 | 7379.899 | 7371.226 | +0.26% |
| Elapsed | 16+8 recovery, 1 MiB | 7349.851 | 7379.874 | 7387.713 | 7377.341 | +0.27% |
| CPU | 16,382+4 recovery, 64 B | 4700.553 | 4659.775 | 4607.885 | 4673.983 | −1.14% |
| Elapsed | 16,382+4 recovery, 64 B | 4710.977 | 4666.020 | 4614.255 | 4680.836 | −1.19% |

## Preallocated decoder IFFT schedules

In the initial `std` implementation, the decoder counted its inverse radix-4 blocks before building
the schedule. Each stage contributes one block per span that intersects
the active prefix. The initial stage starts at a span of four lanes.
Later stages start at 16 lanes and grow by four up to the transform width.
The two vectors reserved their counts up front.

The ARM64 comparison used baseline `4c8cfca2` and Rust 1.100.1 release
builds with `simd-accel`. Field tables and shard buffers were ready before
the cold allocation probe. It counted allocation and reallocation requests
during one selective recovery with an empty decode-plan cache.

| Cold operation | Baseline requests | Candidate requests | Baseline bytes | Candidate bytes |
| --- | ---: | ---: | ---: | ---: |
| 16,382+4 selective recovery, 64 B | 45 | 25 | 2,869,754 | 2,629,690 |

The timing probe linked both revisions in one process and alternated ABBA
and BAAB rounds with one worker. The cold row rotated 64 distinct erasure
patterns across a 16-entry plan cache. The warm row reused one pattern.
The 1 MiB recovery row uses a repeat after the first elapsed run exceeded
the 5% drift gate. Both builds checked recovered bytes and encoded parity.

| Workload | Baseline µs | Candidate µs | Elapsed change | Thread CPU change |
| --- | ---: | ---: | ---: | ---: |
| 10+4 encoding, 64 B | 0.525 | 0.521 | −0.90% | −0.90% |
| 16+8 encoding, 64 B | 1.003 | 0.996 | −0.64% | −0.74% |
| 16+7 encoding, 64 KiB + 64 B | 159.148 | 159.023 | −0.08% | −0.14% |
| 16+8 encoding, 1 MiB | 2564.043 | 2558.622 | −0.21% | −0.13% |
| 10+4 recovery, 64 B | 1.600 | 1.587 | −0.82% | −0.84% |
| 16+8 recovery, 64 B | 3.186 | 3.156 | −0.95% | −0.72% |
| 15+7 recovery, 64 KiB + 64 B | 464.813 | 464.677 | −0.03% | −0.10% |
| 16,382+4 warm recovery, 64 B | 4478.034 | 4473.335 | −0.10% | −0.07% |
| 16,382+4 cold recovery, 64 B | 4555.360 | 4556.650 | +0.03% | −0.02% |
| 16+8 recovery, 1 MiB | 7275.537 | 7283.983 | +0.12% | +0.08% |

The initial preallocation prototype also changed the encoder and forward
FFT plan builders. Its 16+8, 64 B encoding took 6.36% longer in a
drift-qualified run. The shipped reservation applies to the decoder IFFT.

## Preallocated forward decoder schedules

With `std`, GF16 recovery at FFT widths of 64 lanes and above reserves the
forward radix-4 schedule before adding its entries. The smallest radix-4
span is four lanes when the width is a power of four and eight lanes when
the transform has a final radix-2 stage. Each larger stage spans four times
as many lanes and contributes one block per span intersecting the active
prefix. The reservation uses the sum of those block counts.

The ARM64 release probe used baseline `5a210e74`, Rust 1.100.1, `std`,
and `simd-accel`. The allocation
probe initialized field tables and shard buffers before the first recovery
of the measured layout. Requested bytes include reallocations.

| Cold operation | Baseline requests | Candidate requests | Baseline bytes | Candidate bytes |
| --- | ---: | ---: | ---: | ---: |
| 16,382+4 selective recovery, 64 B | 25 | 15 | 2,629,690 | 2,542,474 |

The timing probe used one worker and paired ABBA and BAAB batches in the
same process. The cold recovery row rotated 64 erasure masks across a
16-entry plan cache. The warm rows reused one mask. The probes checked
the parity and recovered bytes. All reported rows passed the 5% drift gate.

| Workload | Baseline µs | Candidate µs | Elapsed change | Thread CPU change |
| --- | ---: | ---: | ---: | ---: |
| 16+8 encoding, 64 B | 1.009 | 0.994 | −1.50% | −1.53% |
| 16+7 encoding, 64 KiB + 64 B | 159.240 | 158.801 | −0.28% | −0.22% |
| 16+8 encoding, 1 MiB | 2570.989 | 2570.678 | −0.01% | −0.04% |
| 10+4 recovery, 64 B | 1.542 | 1.541 | −0.03% | −0.02% |
| 16+8 recovery, 64 B | 3.175 | 3.161 | −0.43% | −0.46% |
| 15+7 recovery, 64 KiB + 64 B | 457.871 | 457.814 | −0.01% | +0.01% |
| 16+8 recovery, 1 MiB | 7561.007 | 7563.647 | +0.03% | +0.00% |
| 16,382+4 warm recovery, 64 B | 4476.558 | 4467.638 | −0.20% | −0.23% |
| 16,382+4 cold recovery, 64 B | 4575.680 | 4534.883 | −0.89% | −0.86% |

## Direct radix-4 lookup for a single output

In a `std` build, a forward FFT of at least 64 lanes can locate each
radix-4 block directly when pruning selects one output. Blocks are ordered
by descending span and increasing lane within each stage. Shifting the
output lane by the stage span’s base-2 exponent gives its block index
within that stage. Shifting the last active lane gives the last block
index and therefore the offset to the next stage.

For 16,382 data shards and four parity shards, this lookup visits seven
radix-4 records in the 32,768-lane transform. The previous loop inspected
2,737 records. Both paths execute the same seven selected blocks and
reuse the same plan vector.

The ARM64 benchmark used baseline `e7b45e62`, Rust 1.100.1, and
`std` with `simd-accel`. Both revisions shared one process and alternated
ABBA and BAAB batches. The isolated FFT cases used prebuilt plans and
initialized workspaces for the 16,382+4 layout with 64-byte shards.
The full recovery probe requested one data shard and checked reconstructed
bytes. The cold wide case rotated 64 erasure masks. The wide cases use
64-byte shards. All reported rows passed the 5% same-side drift gate.

| Workload | Baseline µs | Candidate µs | Elapsed change | Thread CPU change |
| --- | ---: | ---: | ---: | ---: |
| Forward FFT, first data shard | 347.761 | 344.483 | −0.94% | −0.93% |
| Forward FFT, last data shard | 557.386 | 559.994 | +0.47% | +0.47% |
| 10+4 recovery, 64 B | 1.543 | 1.539 | −0.29% | −0.32% |
| 16+8 recovery, 64 B | 3.136 | 3.100 | −1.15% | −1.13% |
| 15+7 recovery, 64 KiB + 64 B | 450.712 | 450.645 | −0.01% | −0.01% |
| 16+8 recovery, 1 MiB | 7097.077 | 7107.233 | +0.14% | +0.15% |
| 16,382+4 warm recovery, first data shard | 4374.954 | 4372.044 | −0.07% | −0.06% |
| 16,382+4 warm recovery, last data shard | 4609.070 | 4607.013 | −0.04% | −0.04% |
| 16,382+4 cold recovery, rotating masks | 4607.950 | 4598.599 | −0.20% | −0.20% |

## Bitmap traversal for multiple radix-4 targets

With `std`, GF16 recovery uses the existing packed FFT target bitmap to
traverse wide radix-4 stages when pruning selects multiple outputs. Each
stage reads the bitmap words covering its active node range. Boundary masks
exclude nodes from adjacent stages. Set bits are visited in lane order and
mapped to the corresponding records in the existing transform plan.

For 16,378 data shards and eight parity shards, the 32,768-lane transform
has 2,737 radix-4 records. The new traversal reads 49 bitmap words and
visits seven records for adjacent outputs or 13 for the first and last
data outputs. Both implementations execute the same butterflies.

The ARM64 benchmark used baseline `a1724578`, Rust 1.100.1 release builds,
`std`, and `simd-accel`. Both revisions ran in one process and alternated
ABBA and BAAB batches. Isolated FFT runs used initialized workspaces and
prebuilt plans. Full recovery used retained shard buffers and verified the
recovered bytes. The cold run rotated 64 masks. The wide and 1,016+8 cases
used 64 B shards. Every reported row passed the 5% drift gate.

| Workload | Baseline µs | Candidate µs | Elapsed change | Thread CPU change |
| --- | ---: | ---: | ---: | ---: |
| Forward FFT, 1,016+8, two distant targets | 28.218 | 28.173 | −0.16% | −0.11% |
| Forward FFT, 16,378+8, adjacent targets | 351.584 | 351.817 | +0.07% | +0.14% |
| Forward FFT, 16,378+8, distant targets | 651.407 | 653.157 | +0.27% | +0.27% |
| 16+8 recovery, 64 B control | 3.174 | 3.157 | −0.52% | −0.52% |
| 16+8 recovery, 1 MiB control | 7155.809 | 7155.062 | −0.01% | −0.04% |
| 1,016+8 warm recovery, two targets | 167.691 | 167.541 | −0.09% | −0.10% |
| 16,382+4 warm recovery, one target | 4333.280 | 4321.855 | −0.26% | −0.27% |
| 16,378+8 warm recovery, adjacent targets | 4363.462 | 4348.503 | −0.34% | −0.35% |
| 16,378+8 warm recovery, distant targets | 4658.927 | 4644.090 | −0.32% | −0.32% |
| 16,378+8 cold recovery, two targets | 4889.948 | 4864.731 | −0.52% | −0.49% |

## Bitmap traversal for radix-2 pairs

On `std`, the final radix-2 stage uses the same bitmap traversal when
pruning selects multiple outputs and the FFT width is at least 64 lanes.
Each marked node maps to a pair of adjacent work lanes and one coefficient
in the shared skew table. Two outputs belonging to the same pair share its
butterfly.

For 16,378+8 with 32,768 work lanes, the final stage covers 8,193 pairs.
The decoder reads the corresponding 129 bitmap words and visits one pair
for adjacent outputs in the same pair, or two for the first and last data
outputs.

The paired ARM64 benchmark used baseline `6b52bd46`, Rust 1.100.1,
`std` with `simd-accel`, and the ABBA/BAAB method above. The isolated
FFT runs included all forward stages. The recovery probe reused buffers,
checked shard bytes and rotated 64 masks for the cold workload. The wide
and 1,016+8 layouts used 64 B shards. Every row passed the 5% drift gate.

| Workload | Baseline µs | Candidate µs | Elapsed change | Thread CPU change |
| --- | ---: | ---: | ---: | ---: |
| Forward FFT, 1,016+8, two distant targets | 20.978 | 21.011 | +0.16% | +0.15% |
| Forward FFT, 16,378+8, adjacent targets | 355.016 | 343.977 | −3.11% | −3.11% |
| Forward FFT, 16,378+8, distant targets | 673.848 | 663.019 | −1.61% | −1.61% |
| 16+8 recovery, 64 B control | 3.615 | 3.599 | −0.43% | −0.43% |
| 16+8 recovery, 1 MiB control | 7285.305 | 7271.416 | −0.19% | −0.20% |
| 1,016+8 warm recovery, two targets | 169.547 | 170.597 | +0.62% | +0.62% |
| 16,382+4 warm recovery, one target | 4476.004 | 4474.548 | −0.03% | −0.00% |
| 16,378+8 warm recovery, adjacent targets | 4456.752 | 4466.571 | +0.22% | +0.23% |
| 16,378+8 warm recovery, distant targets | 4921.371 | 4856.777 | −1.31% | −1.36% |
| 16,378+8 cold recovery, two targets | 5111.197 | 5077.317 | −0.66% | −0.66% |

## Compact schedules in no_std builds

The encoder and decoder share 32-bit radix-4 lane indexes and read
the final radix-2 coefficients from the shared skew table. The
decoder reserves its IFFT schedules by block count and reserves the
forward schedule at widths of 64 lanes and above. At those widths it
uses the same direct single-output and marked-node traversal in both
build modes.

The macOS ARM64 probes used baseline `d2f594b3`, Rust 1.100.1 release
builds with `simd-accel`, and one worker. The allocation probe
initialized the tables and prepared shard buffers before measuring
each operation. It counted allocation and reallocation requests.
Requested bytes are cumulative and include the recovery workspace.

| `no_std` operation, 64 B | Baseline requests | Candidate requests | Baseline bytes | Candidate bytes |
| --- | ---: | ---: | ---: | ---: |
| 16+8 encoding | 6 | 5 | 1,824 | 1,600 |
| 16+8 selective recovery | 9 | 5 | 3,264 | 2,304 |
| 16,378+8 selective recovery | 51 | 8 | 3,981,026 | 2,638,130 |

The timing probes verified output bytes. The paired measurements
alternated ABBA and BAAB batches. The separate executables used the
same build paths and ran in ABBA order. All reported rows passed
the 5% same-side drift gate. Times are mean microseconds per operation.

| `no_std` workload | Baseline µs | Candidate µs | Elapsed change |
| --- | ---: | ---: | ---: |
| Paired encoding, 16+8, 64 B | 0.457 | 0.438 | −4.34% |
| Paired recovery, 16+8, 64 B | 1.330 | 1.207 | −9.24% |
| Paired recovery, 1,016+8, 64 B | 51.032 | 49.943 | −2.14% |
| Paired cold recovery, 16,378+8, 64 B | 1544.762 | 1543.203 | −0.10% |
| Paired encoding, 16+8, 1 MiB | 2136.740 | 2144.249 | +0.35% |
| Paired recovery, 16+8, 1 MiB | 6199.207 | 6185.169 | −0.23% |
| Separate recovery, 16+8, 64 B, repeat 1 | 1.209 | 1.129 | −6.62% |
| Separate recovery, 16+8, 64 B, repeat 2 | 1.206 | 1.135 | −5.92% |
| Separate cold recovery, 16,378+8, 64 B, repeat 1 | 1486.552 | 1474.268 | −0.83% |
| Separate cold recovery, 16,378+8, 64 B, repeat 2 | 1492.323 | 1472.433 | −1.33% |

The paired `std` recovery controls changed by +0.79% for
16+8 at 64 B, +0.88% for 16,378+8 cold recovery at 64 B, and +0.05%
for 16+8 at 1 MiB.

## One buffer per inverse radix-4 schedule

The encoder and decoder build each inverse radix-4 schedule in one
allocation sized by the block count. The initial blocks form a prefix.
The later stages follow in their original order. The builder preserves
the coefficient offset for each caller. Encoder and decoder cache
budgets charge the capacity of the shared buffer.

The macOS ARM64 probes compared baseline `e7056a79` and the candidate using
Rust 1.100.1, release builds with `simd-accel`, and one worker. The
allocation probe initialized field tables and prepared shard buffers before
measurement. It counted allocations and reallocations during one operation,
compared encoded parity, and checked the requested recovered bytes. Bytes
measure cumulative requests.

| Build | Operation, 64 B | Baseline requests | Candidate requests | Baseline bytes | Candidate bytes |
| --- | --- | ---: | ---: | ---: | ---: |
| Both builds | 16+8 encoding | 5 | 5 | 1,600 | 1,472 |
| Both builds | 32+16 encoding | 8 | 6 | 2,880 | 2,720 |
| Both builds | 1,024+32 encoding | 104 | 40 | 34,624 | 30,592 |
| `no_std` | 16+8 selective recovery | 5 | 4 | 2,304 | 2,304 |
| `no_std` | 16,382+4 selective recovery | 8 | 7 | 2,638,130 | 2,638,130 |
| `std` | 16+8 selective recovery | 11 | 10 | 4,884 | 4,868 |

The separate executables used the same source and target paths and
ran in ABBA order. The rows below passed the 5% same-side drift gate.
Times are mean microseconds per operation.

| `no_std` workload, 64 B | Baseline µs | Candidate µs | Elapsed change |
| --- | ---: | ---: | ---: |
| 16+8 recovery | 1.123 | 1.120 | −0.29% |
| 32+16 encoding | 0.874 | 0.860 | −1.57% |
| 1,024+32 encoding | 22.372 | 21.199 | −5.24% |

In the paired ABBA/BAAB controls, 16+8 encoding at 1 MiB changed by
−0.16% with `std` and +0.35% with `no_std`. The 16+8 recovery
controls at 1 MiB changed by −0.66% and −0.45% respectively.

## Shared encoder IFFT storage across data groups

An encoder reserves one radix-4 block buffer for every data group in
a layout, including the final partial group. Each group records its
range in that buffer. The encoder reserves the complete group-plan list
up front. Cache accounting charges the capacity of the shared storage
and the group-plan list.

The macOS ARM64 probes compared baseline `2f77bf34` and the candidate using
Rust 1.100.1 release builds with `simd-accel` and one worker. The allocator
probe initialized field tables and buffers before measuring one encode
and compared parity bytes between versions. Requests count allocations
and reallocations. Bytes measure cumulative requests.

| 64 B encode, both build modes | Baseline requests | Candidate requests | Baseline bytes | Candidate bytes |
| --- | ---: | ---: | ---: | ---: |
| 16+8 | 5 | 4 | 1,472 | 1,224 |
| 32+16 | 6 | 5 | 2,720 | 2,472 |
| 1,024+32 | 40 | 6 | 30,592 | 28,024 |
| 1,024+1 | 11 | 3 | 180,032 | 90,168 |

The 1,024+1 plan has no radix-4 blocks. Pre-sizing the group-plan list
avoids its reallocations, and the list entries take less space.

The separate executables used the same source and target paths.
The first 1,024+1 trial exceeded the 5% same-side drift gate.
Two ABBA repeats passed. The 16+8 and 1,024+32 trials used ABBA
order and passed the same gate. Times are mean microseconds per
operation.

| `no_std` encoding, 64 B | Baseline µs | Candidate µs | Elapsed change |
| --- | ---: | ---: | ---: |
| 16+8 | 0.441 | 0.427 | −3.12% |
| 1,024+1, repeat 1 | 12.345 | 11.157 | −9.63% |
| 1,024+1, repeat 2 | 12.223 | 10.926 | −10.61% |
| 1,024+32 | 22.242 | 22.022 | −0.99% |

The paired 16+8 encoding controls at 1 MiB changed by +0.06% with
`std` and −0.55% with `no_std`. The corresponding recovery controls
changed by −0.59% and −1.11%.
The paired `std` 32+16 encoding control at 64 B changed by +1.35%.

## Direct single-parity encoding

Leopard GF16 uses a transform width of one for a single parity shard.
Both transform directions have zero butterfly stages. The previous
encoder accumulated converted input lanes by XOR. Because XOR commutes
with the layout permutation, the encoder now accumulates directly in
the parity destination in 64 KiB chunks.

The macOS ARM64 probes used baseline `a4123199`, Rust 1.100.1 release
builds with `simd-accel`, and one worker. The paired probe alternated
ABBA and BAAB batches and compared every parity byte. Separate
executables used the same source and target paths and ran in ABBA
order. All reported rows passed the 5% same-side drift gate. Times
are mean microseconds per operation.

| Build | Single-parity encoding | Baseline µs | Candidate µs | Elapsed change |
| --- | --- | ---: | ---: | ---: |
| `std` | 16+1, 64 B | 0.183 | 0.092 | −49.70% |
| `std` | 16+1, 64 KiB + 64 B | 36.754 | 17.680 | −51.90% |
| `no_std` | 16+1, 64 KiB + 64 B | 38.575 | 17.867 | −53.68% |
| `no_std` | 1,024+1, 64 B, separate executables | 10.550 | 3.623 | −65.66% |
| `no_std` | 16+1, 1 MiB, separate executables | 612.109 | 299.195 | −51.12% |
| `std` | 16+1, 1 MiB, separate executables | 646.710 | 301.808 | −53.33% |

For the `std` 16+8, 64 B encoding control, elapsed time changed by
−0.11% in the paired probe and +0.01% in separate executables. The
paired encoding controls at 1 MiB changed by +0.17% with `std` and
+0.20% with `no_std`.

The allocation probe initialized field tables and caller buffers
before measuring one encode. For 16+1 with 64 B shards, both builds
went from two allocation requests totaling 1,208 bytes to zero
requests. For 1,024+1 with 64 B shards, `no_std` went from three
requests totaling 90,168 bytes to one request of 16,384 bytes.
The 16+8 control used four requests totaling 1,224 bytes in both
versions and build modes.

## Direct single-parity recovery

With one parity shard, XOR of all data and parity bytes at each offset
is zero. Recovery reconstructs the missing shard by XORing the other
shards into its validated destination. Encoding and recovery share the
same 64 KiB XOR loop. Standard builds use the existing Leopard scheduler
when a recovery spans multiple eligible chunks.

The macOS ARM64 probe compared the candidate with `b2335c16` using
Rust 1.100.1, release builds, `simd-accel`, and one worker. It compared the
recovered shards byte-for-byte with the originals. Separate executables
used the same source and target paths and ran in ABBA order. The
short-tail rows used paired ABBA/BAAB batches. All reported rows met
the 5% same-side drift limit. Timing is mean microseconds per recovery.

| Build | Recovery | Baseline µs | Candidate µs | Elapsed change |
| --- | --- | ---: | ---: | ---: |
| `no_std` | 16+1 data, 64 B | 0.900 | 0.122 | −86.44% |
| `no_std` | 1,024+1 data, 64 B | 63.054 | 4.959 | −92.14% |
| `no_std` | 16+1 data, 64 KiB + 64 B, paired | 344.066 | 21.842 | −93.65% |
| `no_std` | 16+1 data, 1 MiB | 5239.431 | 337.443 | −93.56% |
| `std` | 16+1 data, 64 KiB + 64 B, paired | 328.811 | 21.579 | −93.44% |
| `std` | 16+1 data, 1 MiB | 5278.068 | 344.600 | −93.47% |
| `std` | 16+1 parity, 64 B | 0.172 | 0.125 | −27.27% |
| `std` | 16+8 data, 64 B, control | 1.030 | 1.024 | −0.50% |

The allocation probe measured the first 16+1 data recovery with 64 B
shards in each build after preparing the source shards. Requests include
the destination buffer and any first-use initialization. The counts
went from 14 to 1 with `std` and from 8 to 1 with `no_std`.

## Fixed 64-byte XOR accumulation

A 64-byte destination uses a fixed array to accumulate the input
shards before storing the completed block. The macOS ARM64 release
build held the accumulator in four 128-bit vector registers across
the input loop. Larger destinations use the existing chunked XOR
loop.

The macOS ARM64 probes compared the candidate with `4a583bcd` using
Rust 1.100.1 release builds, `simd-accel`, and one worker. The paired
probe alternated ABBA and BAAB batches and compared all parity or
recovered bytes. Independent executables used the same source and
target paths. All reported rows passed the 5% same-side drift gate.
Times are mean microseconds per operation.

| Mode | 64 B workload | Baseline µs | Candidate µs | Elapsed change |
| --- | --- | ---: | ---: | ---: |
| `std` | 16+1 encode, paired | 0.122 | 0.081 | −33.60% |
| `std` | 1,024+1 encode, paired | 4.068 | 1.334 | −67.21% |
| `std` | 16+1 data recovery, paired | 0.147 | 0.118 | −19.96% |
| `std` | 1,024+1 data recovery, separate executables | 5.384 | 2.896 | −46.22% |
| `no_std` | 16+1 encode, paired | 0.146 | 0.092 | −37.04% |
| `no_std` | 1,024+1 encode, separate executables | 3.590 | 1.157 | −67.77% |
| `no_std` | 16+1 data recovery, paired | 0.196 | 0.158 | −19.34% |
| `no_std` | 1,024+1 data recovery, separate executables | 4.910 | 2.760 | −43.78% |

Two independent runs of the `std` 1,024+1 encode exceeded the
drift limit. Its table row uses the paired measurement.
The separate `std` 16+8 encoding control at 64 B changed by +2.34%.
The separate `std` 16+1 recovery control at 1 MiB changed by −0.96%.

## Paired input XOR for larger destinations

Single-parity encoding and recovery now update each large destination
chunk once for every two input shards. The first shard initializes
the chunk, and an unpaired remaining input uses one final XOR pass.
Processing stays within 64 KiB chunks, including a short final chunk.

The macOS ARM64 probes compared baseline `b430cca0` and the candidate
using Rust 1.100.1 release builds with `simd-accel` and one worker.
The paired probe alternated ABBA and BAAB batches and verified
parity and recovered bytes. The separate executables used identical
source and target paths. The table reports mean microseconds per
operation for runs within the 5% same-side drift gate.

| Build | Workload | Baseline µs | Candidate µs | Elapsed change |
| --- | --- | ---: | ---: | ---: |
| `std` | 16+1 encoding, 4 KiB, paired | 0.899 | 0.643 | −28.45% |
| `std` | 16+1 encoding, 1 MiB, separate | 320.000 | 250.546 | −21.70% |
| `std` | 32+1 encoding, 1 MiB, paired | 701.292 | 551.893 | −21.30% |
| `std` | 16+1 recovery, 1 MiB, paired | 393.952 | 330.461 | −16.12% |
| `std` | 16+1 recovery, 1 MiB, separate | 387.094 | 302.176 | −21.94% |
| `no_std` | 16+1 encoding, 1 MiB, paired | 341.787 | 270.364 | −20.90% |
| `no_std` | 16+1 recovery, 1 MiB, separate | 366.788 | 299.850 | −18.25% |
| `no_std` | 16+1 recovery, 64 KiB + 64 B, paired | 22.792 | 18.059 | −20.76% |

Both independent `no_std` 1 MiB encoding trials exceeded the drift
gate. A second separate `std` recovery trial also exceeded the gate.
The `no_std` 16+1, 64 B encoding control changed by +2.75% in the
paired probe and −0.26% in separate executables.

## Three-input XOR for larger destinations

Each output chunk starts with the first input shard. Subsequent
passes XOR three input shards into the chunk at a time, with one
pass for the final one or two inputs. The 64-byte destination uses
the fixed-array accumulator.

The macOS ARM64 probes compared baseline `55abb94c` against the
candidate using Rust 1.100.1 release builds with `simd-accel`
and one worker. The paired probe alternated ABBA and BAAB batches
and checked the encoded parity and recovered shard bytes. The
separate executables used identical source and target paths. All
reported rows passed the 5% same-side drift gate. Times are mean
microseconds per operation.

| Build | Workload | Baseline µs | Candidate µs | Elapsed change |
| --- | --- | ---: | ---: | ---: |
| `std` | 16+1 encode, 4 KiB, paired | 0.594 | 0.543 | −8.50% |
| `std` | 16+1 encode, 64 KiB + 64 B, paired | 14.666 | 12.029 | −17.98% |
| `std` | 16+1 encode, 1 MiB, separate | 247.423 | 221.911 | −10.31% |
| `std` | 16+1 data recovery, 1 MiB, paired | 281.026 | 254.685 | −9.37% |
| `no_std` | 16+1 encode, 1 MiB, paired | 241.120 | 214.086 | −11.21% |
| `no_std` | 16+1 data recovery, 1 MiB, paired | 288.687 | 259.823 | −10.00% |
| `no_std` | 16+1 data recovery, 1 MiB, separate | 292.754 | 275.736 | −5.81% |

The separate `std` 16+1, 64 B encoding control changed by +1.61%.
The paired control changed by +6.75%, about four nanoseconds per
operation. Separate runs of the `std` short-tail encode, the `std`
1 MiB recovery and the `no_std` 1 MiB encode exceeded the drift
gate. Their rows use paired measurements.

## Fused initial XOR on Linux and macOS

With at least four input shards, each large destination chunk starts
with the XOR of the first four shards in one write pass. A shorter
input list starts with a copy of its first shard. Further inputs are
processed in groups of up to three.

The probes compared the same candidate source with baseline `f7ddf2f0`
using one worker, release builds, and `simd-accel`. Linux x86_64 used
Rust 1.100.0 and pinned each benchmark process to one logical CPU.
macOS ARM64 used Rust 1.100.1. Each platform used the default target
code generation options for both variants. The probes checked every
output byte.

Both platforms ran an identical-source baseline control first. Its
largest elapsed difference between the two builds was 0.97% on
Linux and 0.16% on macOS. Candidate runs alternated ABBA and BAAB
and were repeated in a separate process. Each table row passed
the 5% same-side elapsed and thread-CPU drift limits on both runs.
The ranges below compare each candidate with its baseline on the
same platform.

| Platform | Build | 16+1 workload | Elapsed reduction across two runs |
| --- | --- | --- | ---: |
| Linux x86_64 | `std` | Encoding, 64 KiB + 64 B | 4.63%–5.57% |
| macOS ARM64 | `std` | Encoding, 64 KiB + 64 B | 6.60%–7.79% |
| Linux x86_64 | `std` | Encoding, 1 MiB | 2.34%–3.58% |
| macOS ARM64 | `std` | Encoding, 1 MiB | 3.87%–4.58% |
| Linux x86_64 | `no_std` | Encoding, 1 MiB | 3.49%–3.74% |
| macOS ARM64 | `no_std` | Encoding, 1 MiB | 4.44%–4.49% |
| Linux x86_64 | `std` | Data recovery, 1 MiB | 1.04%–3.22% |
| macOS ARM64 | `std` | Data recovery, 1 MiB | 5.43%–6.50% |
| Linux x86_64 | `no_std` | Data recovery, 1 MiB | 2.23%–2.97% |
| macOS ARM64 | `no_std` | Data recovery, 1 MiB | 3.28%–6.04% |

For the `std` 16+1 encoding control at 64 B, elapsed change ranged
from −1.74% to +4.16% on Linux and +0.97% to +4.64% on macOS.
The Linux `std` 16+8 recovery control at 64 B increased by 2.06%–2.14%.

Native Linux validation passed the library, destination compatibility
and klauspost alignment tests under both build modes. The standard
library test run reported 511 passed and 5 ignored. macOS passed the
workspace suite and the separate no-std regression suite. Both
platforms passed the published 9.0.0 parity and bidirectional
cross-decoding probe.

## AVX2 single-parity XOR on x86_64

The x86_64 `std` codec checks for AVX2 once per destination of
at least 4 KiB. Both variants use the same chunk loop. Compiling
that loop with AVX2 emitted 256-bit XOR instructions in the Linux
release probe. Smaller destinations and unsupported CPUs use the
portable loop.

The probes compared baseline `e4c3b0f3` with the candidate in release
builds using `simd-accel` and one worker. Linux x86_64 ran natively
with Rust 1.100.0 and affinity to one logical CPU. macOS ARM64 ran
with Rust 1.100.1. Both variants used default target options on
each platform. The probes compared parity and recovered bytes.

Each platform ran an identical-source baseline control first. The
Linux control passed the 5% same-side drift gate. The first macOS
recovery control drifted by 5.72%, so the probe repeated the
control after warming up. The second macOS control passed. Each
reported workload passed the 5% elapsed and thread-CPU drift
gates in two separate processes using ABBA/BAAB order.

| Platform | Build | Single-parity workload | Elapsed reduction across two runs |
| --- | --- | --- | ---: |
| Linux x86_64 | `std` | 16+1 encoding, 4 KiB | 26.11%–27.91% |
| Linux x86_64 | `std` | 16+1 encoding, 64 KiB + 64 B | 10.43%–21.05% |
| Linux x86_64 | `std` | 16+1 encoding, 1 MiB | 5.82%–7.16% |
| Linux x86_64 | `std` | 32+1 encoding, 1 MiB | 22.15%–22.25% |
| Linux x86_64 | `std` | 16+1 data recovery, 1 MiB | 20.90%–23.01% |
| Linux x86_64 | `no_std` | 16+1 data recovery, 1 MiB, portable control | 0.16%–1.73% |
| macOS ARM64 | `std` | 16+1 data recovery, 1 MiB, portable control | 2.07%–4.63% |
| macOS ARM64 | `no_std` | 16+1 data recovery, 1 MiB, portable control | 1.44%–2.35% |

The macOS `std` 16+1, 1 MiB encoding control changed by −0.53%
to +0.08%. The Linux `std` 16+8, 64 B recovery control changed
by +0.66% to +3.50%.

Native Linux library, destination-compatibility and klauspost-alignment
tests passed in both build modes. The range test covers destinations
just below, at, and just above 4 KiB, as well as an unaligned short
tail. macOS passed the workspace and no-std regression suites.
Both platforms passed the published 9.0.0 parity and bidirectional
cross-decoding probe.

## Four-input XOR on x86_64

For a large single-parity output, x86_64 accumulates four input
shards per pass after initializing the chunk. The final partial
batch consumes one, two, or three inputs. ARM64 uses three inputs
per pass. The four-input update applies to both the portable x86_64
build and the runtime-selected AVX2 path.

The probes compared baseline `bb15abb0` and the candidate with one
worker and release builds using `simd-accel`. Linux x86_64 used
Rust 1.100.0 and pinned the benchmark process to one logical CPU.
macOS ARM64 used Rust 1.100.1. Both platforms verified encoded parity
and recovered bytes. The identical-source controls passed the 5%
same-side drift gate on both platforms. Candidate runs alternated
ABBA and BAAB and repeated the comparison in a separate process.
The ranges below include both runs, which passed the elapsed and
thread-CPU drift checks for these workloads.

| Linux x86_64 workload | Build | Elapsed reduction across two runs |
| --- | --- | ---: |
| 16+1 encoding, 4 KiB | `std` | 12.09%–14.42% |
| 16+1 encoding, 64 KiB + 64 B | `std` | 6.34%–9.17% |
| 16+1 encoding, 1 MiB | `std` | 4.21%–4.50% |
| 32+1 encoding, 1 MiB | `std` | 5.31%–5.38% |
| 16+1 data recovery, 1 MiB | `std` | 0.98%–2.87% |
| 16+1 encoding, 1 MiB | `no_std` | 5.32%–5.47% |
| 32+1 encoding, 1 MiB | `no_std` | 5.48%–6.27% |
| 16+1 data recovery, 64 KiB + 64 B | `no_std` | 5.96%–6.36% |

On macOS ARM64, the 16+1, 1 MiB encoding control changed by −0.68%
to −0.21% with `std` and −0.47% to +0.70% with `no_std`. The
32+1, 1 MiB `std` control changed by −0.05% to +4.15%. On Linux,
the 16+1, 64 B `std` recovery control increased by 6.29%–6.75%,
from about 87 ns to 93 ns.

Linux passed the native library, destination-compatibility and
klauspost-alignment tests in both build modes. macOS passed the full
workspace suite and the no-std regressions. Both platforms passed
the published 9.0.0 parity and bidirectional cross-decoding probe.

## AVX-512 single-parity XOR on x86_64

The `std` x86_64 codec prefers AVX-512 when the destination is at
least 4 KiB and the CPU supports AVX-512F and AVX-512BW. AVX2 and
the portable path cover the remaining CPUs. The implementations
share the checked chunk loop. Disassembly of the Linux release
probe confirmed 512-bit loads, XOR, ternary XOR and stores.

The probes compared baseline `b24625e7` against the candidate with
one worker and release builds using `simd-accel`. Linux x86_64 used
Rust 1.100.0 and bound the benchmark process to one logical CPU.
macOS ARM64 used Rust 1.100.1. Both platforms checked parity or
recovered bytes. Identical-source controls passed the 5% same-side
drift gate. The candidate comparison alternated ABBA and BAAB
batches and was repeated in a separate process. The reported
elapsed ranges passed the drift gate in both runs.

| Linux x86_64, `std` | Elapsed reduction across two runs |
| --- | ---: |
| 16+1 encoding, 4 KiB | 7.11%–8.40% |
| 16+1 encoding, 64 KiB + 64 B | 4.37%–4.98% |
| 32+1 encoding, 1 MiB | 6.65%–6.82% |
| 16+1 data recovery, 64 KiB + 64 B | 2.30%–4.75% |
| 16+1 data recovery, 1 MiB | 9.57%–11.35% |

The Linux `std` 16+1, 1 MiB encoding control increased by
1.43%–1.66%. Its Linux `no_std` counterpart changed by −0.09%
to +0.11%. On macOS ARM64, the same `std` encoding control
changed by +0.17% to +0.67%.

Linux passed the native library and destination and alignment
regressions under both build modes. macOS passed the full workspace
and no-std suites. Both platforms passed the published 9.0.0 parity
and bidirectional cross-decoding probe.

## x86_64 SIMD for short single-parity outputs

A layout with at least four input shards can seed a destination
block in one XOR pass. The x86_64 `std` path now checks for
AVX-512 or AVX2 from 512 bytes for those layouts. All layouts remain
eligible at 4 KiB. The 64-byte accumulator handles one complete
block directly.

The probes compared baseline `c5e95982` with the candidate in release
builds using `simd-accel` and one worker. Linux x86_64 used Rust
1.100.0 and pinned each benchmark to one logical CPU. macOS ARM64
used Rust 1.100.1. Both platforms verified parity or recovered shard
bytes. Candidate runs alternated ABBA and BAAB and repeated the
comparison in a new process. The identical-source controls passed
the 5% drift gate on Linux and on the macOS repeat. The initial
macOS control had a 5.35% elapsed difference between identical-source
recovery builds and was excluded.

| Linux x86_64, `std` | Elapsed reduction across two runs |
| --- | ---: |
| 16+1 encoding, 512 B | 34.93%–36.16% |
| 16+1 encoding, 1 KiB | 34.57%–36.90% |
| 16+1 encoding, 2 KiB | 36.64%–38.47% |
| 4+1 encoding, 512 B | 6.20%–8.62% |
| 16+1 data recovery, 512 B | 7.73%–12.60% |
| 16+1 data recovery, 1 KiB | 28.88%–29.40% |
| 16+1 data recovery, 2 KiB | 41.22%–41.33% |

The Linux host selected AVX-512 for eligible outputs. On macOS
ARM64, the `std` 16+1, 1 KiB encoding control changed by −0.62%
to −0.01%. The 512 B recovery control changed by +0.98% to +2.59%.

The paired Linux `std` 2+1, 512 B encoding control uses the portable
path. Its elapsed time increased by 0.86% and 11.91% in the two runs.
The separate-executable retests for that control and for `no_std`
16+1, 64 B recovery exceeded the 5% drift gate, so those measurements
were excluded.

Linux passed the native library, destination, and alignment tests
in both build modes. macOS passed the workspace and `no_std` regression
suites. Both platforms also verified parity bytes and cross-decoded
shards in both directions against the published 9.0.0 release across
200 configurations.

## Direct encoding for two or three inputs

For 128 B through 4032 B shards, the Leopard GF16 single-parity encoder
writes the XOR of two or three data shards directly into the destination
in one pass. This removes the initial shard copy. The 64 B accumulator
and the common chunked XOR remain available through the existing dispatch.

Release builds used `simd-accel` with one worker and compared against
`b18df039` on Linux x86_64 with Rust 1.100.0 and on macOS ARM64 with
Rust 1.100.1. Linux benchmark processes were pinned to one logical CPU.
Each measured workload alternated ABBA and BAAB in two separate starts
and checked exact parity bytes. Identical-source encoding controls at
512 B passed on both hosts. The rows below passed the 5% drift gate
for elapsed and thread CPU time.

| Encoding workload | Linux x86_64 elapsed reduction | macOS ARM64 elapsed reduction |
| --- | ---: | ---: |
| `std` 2+1, 512 B | 4.44%–9.92% | 13.22%–15.53% |
| `std` 2+1, 1 KiB | 9.35%–9.75% | 18.65%–20.04% |
| `std` 3+1, 512 B | 1.47%–1.81% | 13.94%–13.95% |
| `no_std` 2+1, 512 B | 6.69%–10.43% | 10.98%–13.88% |
| `no_std` 3+1, 512 B | 3.83%–4.75% | 13.47%–15.06% |

Independent executable controls for `std` 2+1, 512 B encoding
measured 5.80% lower elapsed time on Linux and 13.77%–14.43% lower
on macOS. The second independent Linux encoding run was excluded
because baseline elapsed drift reached 6.52%.

The Linux `std` 2+1, 256 B `reconstruct_some` control took 7.93%–11.21%
longer in the paired benchmark. Independent executables measured
+0.33% and +10.46% for the same API and shape, a difference of about
0.2 ns and 5.3 ns per call. The paired `no_std` 16+1 recovery controls
also increased by 6.56%–7.01% at 64 B on Linux and 5.09%–5.51% at
2 KiB on macOS. The independent executable checks did not reproduce
those two `no_std` increases.

Linux passed native library, destination, and alignment tests with
`std` and `no_std`. macOS passed the workspace tests and the same
`no_std` regressions. Both hosts matched published 9.0.0 parity bytes
and passed bidirectional cross-decoding across 200 configurations.

## Direct recovery for two or three inputs

After checking the shard mask and buffer lengths, the Leopard GF16
single-parity decoder selects the two or three survivor views by index.
It uses the same one-pass XOR as encoding for 128 B through 4032 B
shards, writing the missing data or parity shard directly.

Release builds used `simd-accel` with one worker against `d0f43f8b`.
Linux x86_64 used Rust 1.100.0 and one pinned logical CPU. macOS ARM64
used Rust 1.100.1. Both probes checked recovered bytes after repeated
`reconstruct_some` calls. The paired runs alternated ABBA and BAAB.
An additional pair of independently built executables ran the same
API on each host. The table reports elapsed time reductions from
independent runs with at most 5% drift in both elapsed and thread CPU
time, on each side of the comparison.

| Recovery workload | Linux x86_64 elapsed reduction | macOS ARM64 elapsed reduction |
| --- | ---: | ---: |
| `std` 2+1, 256 B | 23.76% | 12.67%–14.62% |
| `std` 3+1, 512 B | 19.81% | 7.93%–10.12% |
| `no_std` 2+1, 256 B | 7.46% | 11.09%–11.95% |
| `no_std` 3+1, 512 B | 6.31%–7.98% | 8.25%–8.84% |

Some Linux runs exceeded the 5% drift limit and were excluded.
Same-source, separately linked Linux `std` 2+1 recovery measurements
also differed by 9.98%–12.61% at 256 B. The paired 2+1, 512 B
comparison recorded elapsed reductions of 23.84%–27.30% on Linux
and 10.78%–11.90% on macOS. That Linux result had a 5.80%–9.87%
same-source link difference and had no independent 512 B retest.

The independent `std` 16+1, 512 B recovery control increased by
1.44%–2.47% on Linux and 1.30%–1.87% on macOS. The Linux paired
16+1, 2 KiB control changed sign across repeats. Its same-source
control also varied by up to 16.91%. On macOS, paired 16+1 recovery
controls showed occasional increases of up to 6.08% at 64 B and
7.29% at 2 KiB. The paired `std` 2+1, 512 B encoding control fell
by 2.76%–3.62% on Linux and ranged from −0.81% to +1.25% on macOS.
The independent Linux encoding control exceeded the candidate drift limit.

Linux passed native library, destination, and alignment regressions
in `std` and `no_std`. macOS passed the workspace suite and the
`no_std` regressions. Both hosts passed parity comparisons and
bidirectional cross-decoding against published 9.0.0 across 200
configurations.

## Fixed 128-byte XOR accumulation

The shared Leopard GF16 single-parity XOR kernel keeps the entire
128-byte output in a fixed-size accumulator and writes the destination
once. The 64-byte case uses the same loop with a 64-byte accumulator.
Two- and three-input short layouts continue to use their direct XOR
paths.

Release probes used `simd-accel` with one worker against `e154634b`.
Linux x86_64 used Rust 1.100.0 with timing pinned to one logical CPU.
macOS ARM64 used Rust 1.100.1. Paired processes alternated ABBA and
BAAB batches and checked parity and recovered bytes. The values below
are elapsed changes across two runs with at most 5% same-side drift
in both elapsed and thread CPU time.

| 16+1, 128 B workload | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| `std` encoding | −14.33% to −13.01% | −11.82% to −6.02% |
| `std` data recovery | −6.63% to −6.57% | −4.51% to −3.50% |
| `no_std` encoding | −8.68% to −7.44% | −11.52% to −8.16% |
| `no_std` data recovery | −8.24% to −6.77% | −0.28% to +0.50% |

Independent executables measured `std` data recovery reductions of
5.58%–6.94% on Linux and 3.74%–5.34% on macOS. The qualified independent
Linux `std` encoding run measured an 18.89% reduction. The second
Linux run and both macOS `std` encoding runs exceeded the drift limit.
Independent macOS `no_std` encoding fell by 9.32%–10.61%.

The Linux paired `std` recovery control for 16+1 at 2 KiB ranged
from −12.66% to +8.75%. The paired 2+1, 512 B control ranged from
−13.38% to +7.49%. The macOS `no_std` 16+1, 64 B recovery control
ranged from −1.01% to +6.72%.

Linux passed native library, destination, and alignment tests
in `std` and `no_std`. macOS passed the workspace and `no_std`
regressions. Both platforms matched published 9.0.0 parity bytes
and passed bidirectional cross-decoding across 200 configurations.

## 256-byte XOR on AArch64 and x86_64

The shared Leopard GF16 single-parity kernel uses a fixed-size
accumulator for 256-byte outputs on AArch64. On x86_64 with `std`,
the existing AVX-512 and AVX2 dispatch starts at 256 B for four or
more input shards. An all-architecture 256-byte fixed accumulator
was tested first. It increased Linux `std` 16+1 recovery time by
7.85%–12.96% in the paired runs, so x86_64 uses the SIMD path.

Release probes compared against `9b285f57` with `simd-accel`
and one worker. Linux x86_64 used Rust 1.100.0 and pinned the
process to one logical CPU. The Linux host selected AVX-512.
macOS ARM64 used Rust 1.100.1. Paired probes alternated ABBA and
BAAB and checked output bytes. Each row passed the 5% elapsed
and thread CPU drift gate on both sides.

| 256 B workload | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| `std` 16+1 encoding | −11.40% to −8.43% | −15.02% to −13.05% |
| `std` 16+1 data recovery | −10.12% to −9.47% | −2.73% to −2.18% |
| `std` 4+1 encoding | −1.46% to +2.98% | −7.69% to −6.27% |
| `std` 4+1 data recovery | −5.40% to −4.21% | −0.70% to −0.06% |

Independent 16+1, 256 B runs with `std` confirmed an 11.28%
encoding reduction and a 4.80%–6.18% recovery reduction on Linux.
The qualifying independent macOS runs reduced encoding time by
10.76% and recovery time by 7.32%. Independent macOS `no_std`
runs reduced encoding time by 11.14%–13.62% and recovery time by
4.64%–5.06%. Runs with more than 5% drift were excluded.

The paired Linux `std` 2+1, 256 B recovery control rose by
10.35%–11.04%. The qualifying independent retest changed by
−0.42%. The macOS paired `no_std` 16+1, 512 B encoding control
ranged from −3.11% to +6.04%, and the independent retest measured
−0.92% to −0.07%.

Paired Linux `no_std` recovery showed increases for the 16+1
64 B, 128 B, and 256 B controls. Qualified independent retests
measured −4.87% at 64 B, −2.32% at 128 B, and −8.48% to −0.92%
at 256 B. The changed dispatch is gated to `std` on x86_64.

Linux passed native library, destination, and alignment tests in
`std` and `no_std`. macOS passed the workspace suite and the
`no_std` regressions. Both hosts matched published 9.0.0 parity
bytes and passed bidirectional cross-decoding across 200 configurations.

## Four-input XOR on AArch64

AArch64 now accumulates up to four input shards per pass in the
Leopard GF16 single-parity chunked XOR. For a 16+1 layout, the
first write combines four inputs and the remaining twelve inputs
take three passes. This reduces reads and writes of the destination.

Release probes compared against `e123c0bf` with `simd-accel` and
one worker. macOS ARM64 used Rust 1.100.1. Linux x86_64 used Rust
1.100.0 and pinned each process to one logical CPU. The paired
probes alternated ABBA and BAAB and verified all parity and
recovered bytes. Each row passed the 5% elapsed and thread CPU
drift gate on both sides.

| macOS ARM64 16+1 workload | Paired elapsed reduction |
| --- | ---: |
| `std` encoding, 1 KiB | 2.33%–2.38% |
| `std` encoding, 2 KiB | 2.58%–2.66% |
| `std` encoding, 4 KiB | 2.58%–3.55% |
| `std` data recovery, 4 KiB | 1.96%–2.03% |
| `std` data recovery, 1 MiB | 4.42%–5.14% |
| `no_std` data recovery, 1 MiB | 4.72%–7.20% |

The independent macOS executables measured 0.74%–0.96% lower
`std` encoding time at 1 KiB and 1.24%–2.03% lower `std` data
recovery time at 2 KiB. At 2 KiB, `no_std` recovery fell by
2.94%–4.38% in independent executables, while paired results
ranged from −2.45% to +2.22%.

The baseline and candidate Linux executables built independently
had byte-identical `.text` sections with both `std` and `no_std`.
The paired Linux `std` 2 KiB recovery control ranged from −12.72%
to +18.90%. Independent executables measured +3.94% to +4.22%
for the same workload.

Linux passed native library, destination, and alignment tests in
`std` and `no_std`. macOS passed its workspace and `no_std`
suites. Both platforms matched published 9.0.0 parity bytes
and passed bidirectional cross-decoding across 200 configurations.

## Five-input initial XOR for short outputs

For Leopard GF16 single-parity outputs of at most 4 KiB, x86_64 and
AArch64 can combine five input shards in the initial store when a
four-input batch schedule would leave one trailing shard. The
first store eliminates a separate output read and write for that
shard.

The release comparison used `5f702e0b` as baseline, enabled
`simd-accel`, and used one worker. Linux x86_64 used Rust 1.100.0
and pinned each process to one logical CPU. macOS ARM64 used Rust
1.100.1. Paired runs alternated ABBA and BAAB and checked output
bytes. Independent executables were built from the same source
path and measured in ABBA and BAAB order. The table reports
independent results with at most 5% baseline and candidate drift
in both elapsed and thread CPU time.

| `std` 5+1, 4 KiB workload | Linux x86_64 elapsed reduction | macOS ARM64 elapsed reduction |
| --- | ---: | ---: |
| Encoding | 12.45% | 12.69%–12.97% |
| Data recovery | 5.69%–8.29% | 15.37%–16.38% |

The paired 4 KiB encoding reduction was 11.65%–12.78% on Linux
and 11.99%–12.52% on macOS. The paired Linux 4 KiB recovery
measurements increased by 2.36%–2.68%. The paired macOS recovery
measurements decreased by 16.68%–18.43%. At 1 KiB, paired
`no_std` encoding for 5+1 took 7.19%–9.36% less time on Linux
and 2.85%–3.14% less time on macOS.

Linux paired `std` encoding at 1 KiB increased by 12.23%–13.66%
for 16+1 and 8.39%–13.71% for 17+1. Their separately linked
same-source controls differed by 8.73%–11.83% and 7.66%–12.78%.
Independent 16+1 encoding changed by −0.41% to +1.85%. The
qualifying independent 17+1 retest was 2.63% faster and the three
other independent 17+1 groups exceeded the candidate drift limit.

Linux passed native library, destination, and alignment regressions
in `std` and `no_std`. macOS passed its workspace and `no_std`
suites. Both platforms matched published 9.0.0 parity bytes and
passed bidirectional cross-decoding across 200 configurations.

## One-pass XOR for six or seven inputs

For outputs of at most 4 KiB, the Leopard GF16 chunked XOR kernel
can write the result of exactly six or seven input shards in one
pass on x86_64 and AArch64. The kernel confirms the input count
before writing. On x86_64 with `std`, the seven-input path also
requires an exact iterator size hint. Recovery with an estimated
seven-input count continues through the four-input AVX batches.

Release probes used `simd-accel`, one worker, and `6cedc857` as
the baseline. Linux x86_64 used Rust 1.100.0 and pinned each
benchmark process to one logical CPU. macOS ARM64 used Rust 1.100.1.
Paired probes alternated ABBA and BAAB and checked parity and
recovered bytes. The rows passed the 5% same-side elapsed and
thread CPU drift limits.

| `std` 4 KiB workload | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| 6+1 encoding | −11.48% to −10.43% | −8.68% to −7.31% |
| 7+1 encoding | −10.10% to −10.07% | −7.58% to −6.79% |
| 6+1 data recovery | −3.80% to +4.73% | −13.12% to −9.31% |
| 7+1 data recovery | +8.01% to +15.06% | −10.92% to −7.94% |

The independent `std` 7+1 encoding run that passed the drift gate
measured a 3.95% reduction on Linux and 8.00% on macOS. Independent
`std` 7+1 recovery measured reductions of 4.01%–5.78% on Linux
and 1.96%–8.43% on macOS. One qualifying macOS `std` 6+1
recovery run measured a 4.85% reduction. Both independent Linux
`std` 6+1 recovery runs exceeded the candidate drift limit.

In the paired Linux `std` 5+1 recovery control at 4 KiB, elapsed
time increased by 13.75%–15.33%. The same-source paired builds
differed by 13.46%–17.07% for that workload. In an earlier
independent retest of the unrestricted six- and seven-input
candidate, the qualifying 5+1 control increased by 2.04%.

Linux passed native library, destination, and alignment tests
in `std` and `no_std`. macOS passed its workspace and
`no_std` suites. Both platforms matched 9.0.0 parity bytes
and passed bidirectional cross-decoding across 200 configurations.

## One-pass XOR for eight inputs at 4 KiB

The Leopard GF16 single-parity encoder and decoder can write a
4 KiB output from exactly eight input shards in one pass on x86_64
and AArch64. This kernel dispatches separately from the existing
chunked kernel. On x86_64 with `std`, it requires an exact iterator
size hint. Recovery with an estimate continues through the
four-input AVX batches. The initial 512 B implementation increased
macOS `std` encoding time by 3.45%–4.04%.

The release probes used `simd-accel`, one worker, and `1d03950e`
as the baseline. Linux x86_64 used Rust 1.100.0 and pinned the
benchmark to one logical CPU. macOS ARM64 used Rust 1.100.1.
The paired runs alternated ABBA and BAAB and checked parity and
recovered bytes. The rows passed the 5% same-side drift limit
for elapsed and thread CPU time.

| 8+1 at 4 KiB | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| `std` encoding | −11.29% to −10.38% | −4.97% to −4.40% |
| `no_std` encoding | −11.72% to −10.14% | −5.49% to −4.45% |
| `std` data recovery | +12.95% to +14.27% | −5.78% to −4.75% |
| `no_std` data recovery | −7.44% to −6.45% | +4.15% to +5.10% |

The qualifying independent Linux `std` retest measured 5.20%
lower encoding time. Independent Linux `no_std` encoding and
recovery fell by 12.96%–15.50% and 9.43%–10.06%, respectively.
Independent macOS `std` encoding fell by 5.84%–6.69% and
recovery by 3.92%–6.04%. Independent macOS `no_std` recovery
ranged from −1.71% to +3.00%.

The separately linked Linux `std` same-source recovery builds
differed by 20.26%–23.44% at 8+1 and by 8.59%–8.70% at 7+1.
The qualifying independent Linux `std` 8+1 recovery control
increased by 1.79%. The independent Linux `no_std` 16+1 recovery
control ranged from −1.12% to +0.79%.
The qualifying independent Linux `std` 7+1 recovery retest
increased by 3.44%.

Linux passed native library, destination, and alignment regressions
in `std` and `no_std`. macOS passed its workspace and `no_std`
suites. Both platforms matched published 9.0.0 parity bytes
and passed bidirectional cross-decoding across 200 configurations.

## Larger eight-input XOR outputs

The single-pass Leopard GF16 XOR kernel for exactly eight inputs
now covers outputs from 4 to 16 KiB on AArch64 and from 4 to 64 KiB
on x86_64. In x86_64 `std` builds, recovery with an estimated
input count continues through the four-input AVX batches.
The initial AArch64 64 KiB limit increased paired `std` recovery
time at 32 KiB by 9.92%–14.63%. The final limit keeps that
workload on the chunked path.

Release probes used `simd-accel`, one worker, and `989e757b`
as the baseline. Linux x86_64 used Rust 1.100.0 and pinned each
process to one logical CPU. macOS ARM64 used Rust 1.100.1.
Both hosts alternated ABBA and BAAB and checked parity and
recovered bytes. The paired results below met the 5% same-side
drift limit for elapsed and thread CPU time.

| 8+1 workload | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| `std` encoding, 16 KiB | −7.37% to −6.45% | −16.99% to −16.42% |
| `std` data recovery, 16 KiB | +4.72% to +6.13% | −9.63% to −8.66% |
| `std` encoding, 64 KiB | −7.61% to −7.41% | −1.10% to +0.12% |
| `no_std` encoding, 64 KiB | −14.18% to −13.16% | +0.12% to +0.14% |
| `no_std` data recovery, 64 KiB | −8.82% to −8.17% | −1.09% to −0.26% |

Independent `std` executables at 16 KiB encoded 13.85% faster
in the qualifying Linux run and 15.14%–15.74% faster on macOS.
The independent macOS `std` 16 KiB recovery tests reduced elapsed
time by 1.55%–2.57%. At 64 KiB, independent Linux `std` encoding
fell by 12.05%–13.77%. Linux `no_std` encoding and recovery
fell by 13.85%–13.87% and 11.66%–14.04%, respectively.

The qualifying independent Linux `std` 64 KiB recovery control
increased by 6.47%. Separately linked same-source paired controls
for that workload differed by 12.07%–16.59%. The final macOS
`std` 32 KiB recovery control ranged from −1.55% to +0.37%.

Linux passed native library, destination, and alignment tests in
`std` and `no_std`. macOS passed its workspace and `no_std`
suites. Both platforms matched published 9.0.0 parity bytes
and passed bidirectional cross-decoding across 200 configurations.

## Exact count for eight-input recovery

After validating an 8+1 layout with one erasure, the x86_64 `std`
decoder supplies exactly eight survivor views to the existing
single-pass XOR kernel for shards from 8 to 64 KiB. A shard in this
range fits in one recovery chunk.

Release probes compared against `faac0c7d` with `simd-accel` and
one worker. Linux x86_64 used Rust 1.100.0 and one pinned logical
CPU. macOS ARM64 used Rust 1.100.1. Both hosts checked parity and
recovered bytes. Independent executables used the same source and
target paths in ABBA and BAAB order. Reported runs passed the 5%
same-side drift gate in elapsed and thread CPU time.

| `std` Linux x86_64 8+1 data recovery | Independent elapsed reduction |
| --- | ---: |
| 8 KiB | 4.28%–6.56% |
| 16 KiB | 8.04%–9.55% |
| 64 KiB | 11.46% in one qualifying run |

Paired Linux recovery measured 1.19%–5.56% lower elapsed time at
16 KiB and 2.45%–3.94% lower at 32 KiB. The paired 64 KiB tests
increased by 2.14%–7.99%. At 64 KiB, separately linked same-source
paired controls differed by 1.25%–18.43%, and the second
independent candidate run exceeded the drift limit.

The independent Linux `std` 16+1, 4 KiB recovery control ranged
from −1.05% to +3.48%. The equivalent macOS control had one
qualifying run at +3.41%. The recovery dispatch change is enabled
for x86_64 `std` builds.

Linux passed native library, destination, and alignment tests
in `std` and `no_std`. macOS passed its workspace and `no_std`
suites. Both hosts matched published 9.0.0 parity bytes and passed
bidirectional cross-decoding across 200 configurations.

## Tiled eight-input XOR on x86_64

The x86_64 `std` AVX2 and AVX-512 kernels can write eight-input
outputs larger than 64 KiB in 64 KiB tiles. Each tile combines
the eight inputs in one output write pass. The single-parity
decoder supplies an exact survivor count to each recovery job
and uses the existing recovery scheduling policy.

The release comparison used `8520dd91` as baseline, enabled
`simd-accel`, and used one worker. Linux x86_64 used Rust 1.100.0
and pinned each process to one logical CPU. macOS ARM64 used Rust
1.100.1. Paired probes alternated ABBA and BAAB and checked
every parity and recovered byte. The following rows passed
the 5% same-side drift limit for elapsed and thread CPU time.

| `std` 8+1 workload | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| Encoding, 64 KiB + 64 B | −15.32% to −12.48% | −0.44% to 0.00% |
| Data recovery, 64 KiB + 64 B | −4.73% to −3.89% | −0.58% to −0.24% |
| Encoding, 1 MiB | −8.57% to −8.51% | −0.16% to −0.08% |
| Data recovery, 1 MiB | −7.08% to −6.87% | +1.02% to +1.72% |

Independent Linux `std` executables measured 7.79%–7.99% lower
encoding time and 7.44%–8.11% lower recovery time at 1 MiB.
Independent Linux recovery for 64 KiB + 64 B took
19.13%–19.68% less time. Independent macOS `std` 1 MiB
encoding increased by 0.41%–0.55%. The qualifying macOS
1 MiB recovery run increased by 1.24%.

The paired Linux `std` 64 KiB recovery control increased by
10.39%–18.39%. The two qualifying independent retests for that
same size ranged from −1.28% to +0.23%. The independent Linux
`std` 16+1, 4 KiB recovery control increased by 1.61%–2.22%.

Linux passed native library, destination, and alignment tests in
`std` and `no_std`. macOS passed its workspace and `no_std`
suites. Both platforms matched published 9.0.0 parity bytes and
passed bidirectional cross-decoding across 200 configurations.

## Folding a trailing input into larger outputs

The four-input Leopard GF16 XOR path can fold a lone trailing
input into the first write of each output chunk on x86_64 and
AArch64. For outputs larger than 4 KiB, the kernel uses that
grouping when the iterator reports an exact input count, or
when x86_64 `no_std` supplies an upper bound. The first AArch64
candidate used the upper bound for large recovery workloads.
Its paired `std` 5+1, 64 KiB recovery measures increased by
40.86%–41.35%.

The release probes compared against `05a623fe` with
`simd-accel` and one worker. Linux x86_64 used Rust 1.100.0
and pinned the benchmark to one logical CPU. macOS ARM64 used
Rust 1.100.1. Paired runs alternated ABBA and BAAB and checked
parity and recovered bytes. Each row met the 5% same-side
drift limit in elapsed and thread CPU time.

| 64 KiB encoding workload | Linux x86_64 elapsed reduction | macOS ARM64 elapsed reduction |
| --- | ---: | ---: |
| `std` 5+1 | 22.91%–23.08% | 21.91%–25.78% |
| `std` 9+1 | 13.04%–16.52% | 11.57%–11.70% |
| `no_std` 5+1 | 18.87%–18.97% | 19.16%–21.38% |
| `no_std` 9+1 | 10.54%–10.56% | 11.23%–11.35% |

Independent Linux `std` 5+1 encoding at 64 KiB fell by
17.26%–19.38%. Independent `std` 9+1 encoding fell by
10.76% on Linux and 14.50% on macOS in the qualifying runs.
The qualifying macOS `no_std` 5+1 encoding run fell by 19.70%.
Independent macOS `std` 5+1 encoding runs exceeded the drift
limit, including the retests.

The qualifying independent Linux `no_std` 5+1 recovery run at
64 KiB fell by 15.60%. Paired Linux `std` recovery at the same
layout increased by 16.38%–17.01%. Independent retests ranged
from −2.64% to +1.01%. The qualifying independent Linux
`std` 8+1, 64 KiB recovery control increased by 2.17%.

Linux passed native library, destination, and alignment tests
in `std` and `no_std`. macOS passed the workspace and `no_std`
suites. Both platforms matched published 9.0.0 parity bytes and
passed bidirectional cross-decoding across 200 configurations.

## Sixteen-input SIMD batches and AVX2 dispatch

For x86_64 `std` single-parity outputs of at least 16 KiB with
exactly sixteen inputs, the AVX2 and AVX-512 kernels process two
eight-input batches within each 64 KiB tile. The first batch
initializes the destination and the second accumulates into
that same tile. Recovery supplies the exact count after
validating the surviving views.

The AVX2 runtime check now runs before the portable fallback
for outputs larger than 64 KiB. With AVX-512 unavailable, this
lets the eight-input path use the tiled AVX2 kernel.

Release probes compared against `6912b549` with `simd-accel`
and one worker. Linux x86_64 used Rust 1.100.0 and pinned each
benchmark process to one logical CPU. macOS ARM64 used Rust
1.100.1. Paired probes alternated ABBA and BAAB and checked
parity and recovered bytes. Reported rows passed the 5%
same-side elapsed and thread CPU drift limits.

| `std` 16+1 at 1 MiB | Linux x86_64 paired reduction | Linux x86_64 independent reduction |
| --- | ---: | ---: |
| Encoding | 8.36%–9.87% | 9.86%–10.34% |
| Data recovery | 7.03%–7.68% | 8.70%–9.14% |

Independent Linux `std` 8+1, 1 MiB controls changed by
−0.14% to −0.12% for encoding and −2.88% to −0.04% for
recovery. The qualifying independent macOS `std` 16+1,
1 MiB controls changed by −0.16% for encoding and +2.21%
for recovery.

The paired Linux `std` 8+1, 64 KiB recovery control increased by
15.12%–21.10%. The qualifying independent retest increased by
3.85%. The second independent baseline exceeded the drift limit.

A separate Linux probe disabled the AVX-512 checks in the GF16
XOR source and ran native AVX2 on the same host. At 1 MiB, 8+1
encoding fell by 5.20%–5.68% and data recovery fell by 4.75%
in the qualifying run. For 16+1, 1 MiB encoding fell by
5.42%–5.72% and the qualifying recovery run fell by 5.81%.
The qualifying 8+1, 64 KiB + 64 B recovery run fell by 16.25%.
The AVX2 probe also matched scalar XOR for unaligned ranges
and partial final tiles.

Linux passed native library, destination, and alignment tests in
`std` and `no_std`. macOS passed its workspace and `no_std`
suites. Both hosts matched published 9.0.0 parity bytes and
passed bidirectional cross-decoding across 200 configurations.

## Direct splitting for one parallel recovery destination

A single Leopard recovery destination with default job sizing is
split directly into disjoint Rayon chunks. The scheduler computes
the same chunk-aligned group size from the configured worker limit
and minimum shard size. The last group keeps the short tail. The
generic job builder in this revision handled multiple destinations
and minimums greater than one byte per job.

The release probes compared against `0a10a796` with GF16 and
`simd-accel`. Linux x86_64 used Rust 1.100.0 with the process
restricted to four logical CPUs. macOS ARM64 used Rust 1.100.1.
The probes used dedicated Rayon pools and checked every recovered
byte. Independent executables ran in ABBA and BAAB order.
Process CPU time includes the worker threads. Timing comparisons
used a 5% baseline and candidate drift limit for both elapsed
and process CPU time.

The allocation probe warmed both codecs, counted allocations and
reallocations across 64 public recovery calls, and checked the
recovered bytes. Linux and macOS measured the same counts.

| `std` GF16 recovery | Workers | Requests per call before | Requests per call after |
| --- | ---: | ---: | ---: |
| 8+1, 64 KiB + 64 B, one target | 2 | 5 | 1 |
| 8+1, 256 KiB, one target | 4 | 7 | 1 |
| 16+1, 1 MiB, one target | 4 | 7 | 1 |
| 16+4, 256 KiB, two targets | 4 | 8 | 8 |
| 8+1, 256 KiB, 64 KiB minimum per job | 4 | 7 | 7 |

At 64 KiB + 64 B, qualifying elapsed runs fell by 2.97% on Linux
and 1.11%–1.68% on macOS. The qualifying four-worker 256 KiB
Linux measurements increased by 0.29%–1.82%, and the macOS
measurements exceeded the drift limit in process CPU or elapsed
time. At 1 MiB, Linux elapsed time increased by 0.11%–4.23%.
The qualifying macOS run fell by 4.45%. The allocation reduction
held across both hosts even where elapsed changes were small or
could not be measured consistently.

After the workspace dependency refresh in `efe583f2`, Linux
passed the native library, destination, and alignment suites with
`std` and `no_std`. macOS passed the workspace and `no_std`
suites. The scheduling test checked full output coverage under
a four-worker limit with a short tail. Both hosts matched
published 9.0.0 parity bytes and passed bidirectional cross-decoding
across 200 configurations.

## Single-destination recovery with a job size minimum

With a minimum number of bytes per job, Leopard computes the same
chunk-aligned boundaries as the previous scheduler. A single
destination is divided into the larger groups, the regular groups,
and the final group with any short tail. Rayon receives the disjoint
output slices directly. Multi-destination recovery uses the generic
job builder and shares the same group-width calculation.

Release probes compared against `2618a4cb` using GF16,
`simd-accel`, and dedicated Rayon pools. Linux x86_64 used Rust
1.100.0 and a process restricted to four logical CPUs. macOS ARM64
used Rust 1.100.1. Each probe verified the recovered bytes.
Allocation measurements counted allocations and reallocations
over 64 warmed public recovery calls. Both hosts measured the
same counts.

| Single-destination GF16 recovery | Workers | Requests per call before | Requests per call after |
| --- | ---: | ---: | ---: |
| 8+1, 64 KiB + 64 B, 64 B minimum per job | 2 | 5 | 1 |
| 8+1, 576 KiB + 64 B, 128 KiB minimum per job | 4 | 7 | 1 |
| 16+1, 1 MiB, 128 KiB minimum per job | 4 | 7 | 1 |

Independent runs followed ABBA and BAAB order and used a 5% drift
limit for elapsed and process CPU time. At 1 MiB, qualifying
elapsed measurements fell by 4.16%–4.61% on Linux and by 1.52%
in one macOS run. At 64 KiB + 64 B, elapsed changes ranged from
−0.27% to +1.50% on Linux and −1.00% to +0.15% on macOS.
The default two-worker control used one allocation request per
call in both builds, and the two-destination control used eight.

The scheduler regression verified exact group offsets and full
coverage for unequal groups with a short tail. Linux passed the
native library, destination, and alignment tests in `std` and
`no_std`. macOS passed the workspace and `no_std` suites. Both
hosts matched published 9.0.0 parity bytes and passed bidirectional
cross-decoding across 200 configurations.

## Shared slice storage for multiple destinations

The Leopard parallel scheduler stores disjoint output slices for
all jobs in one buffer, in job and destination order. Up to four
remaining destination views are stored inline while the scheduler
builds the slices. The existing group boundaries determine the
input offsets and the length of each output slice.

Release probes compared against `3e7692c3` using GF16,
`simd-accel`, and dedicated Rayon pools. Linux x86_64 used Rust
1.100.0 and a process restricted to four logical CPUs. macOS ARM64
used Rust 1.100.1. Both probes checked recovered bytes. Counts
include allocations and reallocations across 64 warmed calls,
reported per call. The two hosts measured the same counts.

| GF16 parallel recovery | Workers | Requests before | Requests after |
| --- | ---: | ---: | ---: |
| 8+2, 64 KiB + 64 B, two targets | 2 | 6 | 4 |
| 16+4, 256 KiB, two targets | 4 | 8 | 4 |
| 16+4, 256 KiB, four targets | 4 | 10 | 6 |
| 16+8, 256 KiB, six targets | 4 | 12 | 9 |
| 16+4, 576 KiB + 64 B, two targets, 128 KiB minimum per job | 4 | 8 | 4 |

Independent executables used ABBA and BAAB with a 5% same-side
drift limit for elapsed and process CPU time. Linux elapsed time
fell by 0.62%–2.02% for the short-tail two-worker case and by
0.89%–1.73% for the four-worker job-minimum case. The other Linux
multi-destination cases changed by less than 1%. All macOS
multi-destination elapsed changes were within 1%. The
single-destination allocation control measured one request per
call in both builds.

The scheduler regression verified job offsets, destination order,
and full output coverage for zero, one, two, and five destinations
with unequal groups and a short tail. Linux passed native library,
destination, and alignment tests in `std` and `no_std`. macOS
passed the workspace and `no_std` suites. Both platforms matched
published 9.0.0 parity bytes and passed bidirectional cross-decoding
across 200 configurations.

## Inline job storage for multiple destinations

Multi-destination Leopard recovery stores up to four job ranges
and sixteen output slices inline. A larger job or slice buffer
uses heap storage. The scheduler keeps the same boundaries
and destination order.

Release probes compared against `b3ec25be` using GF16,
`simd-accel`, and dedicated Rayon pools. Linux x86_64 used Rust
1.100.0 and a process restricted to four logical CPUs. macOS ARM64
used Rust 1.100.1. Both hosts checked the recovered bytes and
measured the same allocation counts. The probe counted allocations
and reallocations across 64 warmed calls, reported per call.

| GF16 multi-destination recovery | Workers | Requests before | Requests after |
| --- | ---: | ---: | ---: |
| 8+2, 64 KiB + 64 B, two targets | 2 | 4 | 2 |
| 16+4, 256 KiB, two targets | 4 | 4 | 2 |
| 16+4, 256 KiB, four targets | 4 | 6 | 4 |
| 16+8, 256 KiB, six targets | 4 | 9 | 8 |
| 16+4, 512 KiB, two targets | 8 | 4 | 3 |
| 16+4, 576 KiB + 64 B, two targets, 128 KiB minimum per job | 4 | 4 | 2 |

The eight-worker case was measured for allocations. Independent
timing executables used ABBA and BAAB with a 5% same-side
elapsed and process CPU drift limit. At four workers with two
targets and 256 KiB shards, elapsed time fell by 0.23%–0.26%
on Linux and 0.72%–0.82% on macOS. Across the measured
multi-destination cases, Linux changes ranged from −2.14% to
+1.26% and macOS changes were within 1%.

The single-destination control used one allocation request per call
in both builds. The qualifying Linux timing retests for that control
increased by 0.31%–4.26%. The macOS timing controls ranged from
−0.88% to −0.44%.

Linux passed the native library, destination, and alignment suites
with `std` and `no_std`. macOS passed the workspace and `no_std`
suites. Both hosts matched published 9.0.0 parity bytes and passed
bidirectional cross-decoding across 200 configurations.

## Reserve storage for actual recovery groups

The Leopard scheduler reserves job ranges and output slices from
the number of groups it will create. The default group width is a
whole number of chunks, so grouping can yield fewer groups than
the worker limit. Reserving fewer entries lets small job and slice
buffers fit inline. Group boundaries and recovery offsets use the
existing scheduling rules.

Release probes compared against `85ab21f6` with GF16,
`simd-accel`, and dedicated Rayon pools. Linux x86_64 used
Rust 1.100.0 with affinity to eight logical CPUs. macOS ARM64 used
Rust 1.100.1. Both hosts checked the recovered bytes and counted
allocations and reallocations across 64 warmed calls. They
measured the same per-call counts.

| GF16 recovery workload | Workers | Groups | Requests before | Requests after |
| --- | ---: | ---: | ---: | ---: |
| 16+4, 384 KiB, four targets | 5 | 3 | 6 | 4 |
| 16+4, 448 KiB + 64 B, four targets, limit of eight jobs | 5 | 4 | 6 | 4 |
| 16+4, 576 KiB, three targets | 8 | 5 | 5 | 4 |

Independent runs followed ABBA and BAAB with a 5% same-side
elapsed and process CPU drift limit. The eight-worker case was
measured for allocations. At 448 KiB + 64 B, elapsed time fell
by 0.15%–1.16% on Linux and ranged from −0.20% to +0.10% on
macOS. At 384 KiB, Linux changed by +0.09% to +0.38% and macOS
by −1.08% to +0.86%.

Linux passed native library, destination, and alignment regressions
in `std` and `no_std`. macOS passed its workspace and `no_std`
suites. Both hosts matched published 9.0.0 parity bytes and passed
bidirectional cross-decoding across 200 configurations.

## One staging buffer for generic Leopard recovery

Generic Leopard recovery gives each requested destination a disjoint
slice of one staging buffer. Decode finishes before publication and
destinations are published in shard order. The compatibility suite
covers a short destination after an earlier successful publication
and verifies that an unrequested missing shard is skipped.

Release probes compared against `7b354465` with GF16,
`simd-accel`, and dedicated Rayon pools. Linux x86_64 used Rust
1.100.0 with affinity to eight logical CPUs. macOS ARM64 used Rust
1.100.1. Both hosts checked recovered bytes and measured the
same allocation counts for the multi-destination workloads.
Counts include allocations and reallocations across 64 warmed
calls, reported per call.

| GF16 recovery workload | Workers | Requests before | Requests after |
| --- | ---: | ---: | ---: |
| 16+4, 16 KiB, four targets | 1 | 4 | 1 |
| 16+4, 256 KiB, two targets | 4 | 2 | 1 |
| 16+4, 256 KiB, four targets | 4 | 4 | 1 |
| 16+8, 256 KiB, six targets | 4 | 8 | 3 |

Independent executable runs followed ABBA and BAAB with a 5%
same-side elapsed and process CPU drift limit. On the Linux
host, the 256 KiB four-target case reduced elapsed time by
47.75%–47.89% and process CPU time by 19.82%–19.96%. The
six-target case reduced elapsed time by 56.50%–57.02% and
process CPU time by 26.48%–27.11%. The macOS 256 KiB
four-target elapsed changes ranged from −1.02% to +0.21%,
and the qualifying six-target run changed by −1.43%.

An independent Linux retest reproduced the 256 KiB four-target
result, with elapsed time down 48.01%–48.18% and process CPU time
down 20.11%–20.12%. The Linux two-target case at 256 KiB stayed
within 1.52% of baseline elapsed time. At 16 KiB on macOS, the
qualifying serial four-target run took 4.06% longer. In the Linux
single-target 64 KiB + 64 B control, one run qualified at +6.74%
elapsed time. The other initial run and both independent retests
exceeded the drift limit, leaving the change for that control unresolved.

The diagnostic overlay observes each decoded shard's range within
the shared buffer. Historical diagnostic source digests still bind
their original fixtures.

Both hosts passed the destination and alignment regressions in
`std` and `no_std` with SIMD enabled. Both also matched the
published 9.0.0 parity bytes and cross-decoded in both directions
across 200 configurations. Linux passed the 138 diagnostic unit
tests. macOS passed the workspace tests with the fuzz package
excluded, plus Clippy and rustdoc.

## Balance GF16 single-parity tail jobs

When a 16+1 layout has shard lengths above 64 KiB and below 128 KiB,
parallel XOR recovery splits the output on 16 KiB boundaries. With
two jobs and 64 KiB + 64 B per shard, the jobs now cover 48 KiB
and 16 KiB + 64 B. The previous split was 64 KiB and 64 B.
The scheduler keeps the two-job cap and honors the configurable
minimum shard and job sizes. This applies to missing data and parity.

Native release probes compared against `52956c32` with SIMD enabled,
reused `ShardSlot` destinations, and checked recovered bytes. They ran
ABBA and BAAB in dedicated Rayon pools and excluded comparisons with
more than 5% same-side drift in elapsed or process CPU time. Linux
x86_64 used Rust 1.100.0 with affinity to eight logical CPUs. macOS
ARM64 used Rust 1.100.1.

| 16+1 recovery, 64 KiB + 64 B, two workers | Linux elapsed | macOS elapsed |
| --- | ---: | ---: |
| Missing data | −37.89% (one qualifying retest) | −20.51% to −18.94% |
| Missing parity | −36.50% (one qualifying run) | −20.78% to −20.03% |

In the qualifying Linux cases, process CPU time fell 37.84% for
data and 36.52% for parity. On macOS, process CPU time fell
6.97%–9.01% for data and 8.37%–9.01% for parity.

An earlier candidate applied finer chunks to additional layouts and
slowed the macOS 8+1 tail control with a configured job minimum.
The final split is limited to the 16+1 tail case. The 8+1 default tail
control exceeded the drift limit in both orders on both platforms.
For the 16+1 1 MiB control with four workers and a 128 KiB minimum
per job, Linux had one qualifying run at −2.11% elapsed. The two
qualifying macOS runs were −0.60% and +5.41%.

Both native builds passed SIMD-enabled `std` and `no_std` recovery
and alignment regressions. The published 9.0.0 compatibility probe
matched parity bytes and passed bidirectional cross-decoding across
200 configurations on each host. macOS also passed the workspace
suite with the fuzz package excluded, Clippy, and rustdoc.

## Size uncached GF16 decode work to the tail

When a full GF16 FFT workspace exceeds the 4 MiB per-thread budget,
a parallel job that covers only a short tail sizes its workspace to
that tail. For 128 FFT lanes and a 64 B tail, the lane allocation drops
from 8 MiB to 8 KiB. Jobs with a full chunk still use full-sized
workspaces. Jobs that fit the existing cache budget keep a common
full workspace shape for reuse.

Native release probes compared against `799770d8` with SIMD enabled.
Two Rayon workers recovered two data shards through `reconstruct_some`
with reusable `ShardSlot` storage and checked the recovered bytes.
Allocation totals are per call across 64 warmed operations, including
all worker threads and reallocation requests. Linux x86_64 used Rust
1.100.0 with affinity to eight logical CPUs. macOS ARM64 used Rust
1.100.1.

| GF16 recovery workload | Linux requested MiB per call | macOS requested MiB per call |
| --- | ---: | ---: |
| 64+4, 64 KiB + 64 B | 16.25 → 8.19 | 16.13 → 8.13 |
| 64+4, 128 KiB + 64 B | 16.38 → 8.31 | 16.25 → 8.25 |
| 64+4, 128 KiB | 16.38 → 16.38 | 16.25 → 16.25 |
| 32+4, 64 KiB + 64 B | 8.25 → 4.19 | 0.13 → 0.13 |

The 32+4 full workspace exceeds the Linux budget once conversion
scratch is included. It fits on macOS ARM64 with fused conversion.

All listed ABBA and BAAB comparisons met a 5% same-side drift limit
for elapsed and process CPU time. In the 64+4 tail cases, Linux
elapsed time fell by 0.39%–1.49% and process CPU time fell by
2.86%–3.86%. macOS elapsed changes ranged from −0.70% to +0.78%,
while process CPU time fell by 0.25%–2.78%. The 64+4 aligned
control stayed within 0.75% of baseline elapsed time on both hosts.

An independent Linux retest reproduced the 64 KiB + 64 B allocation
total. Its elapsed time fell by 0.52%–0.57%. The retest at
128 KiB + 64 B fell by 1.42%–3.41%.

Both native builds passed SIMD-enabled `std` and `no_std` recovery
and alignment regressions, including the new large-workspace
allocation test in `std`. Both matched published 9.0.0 parity bytes
and cross-decoded in both directions across 200 configurations.
macOS passed workspace tests with the fuzz package excluded, plus
Clippy and rustdoc. Linux passed 138 diagnostic unit tests.

## Balance wide GF16 FFT tail jobs

For eligible shards just above 64 KiB, parallel GF16 FFT recovery
moves 16 KiB of work from the first job to the second. The scheduler
uses the 48 KiB boundary only when the full workspace exceeds the
thread cache budget and the enlarged second workspace fits it. The
split maintains the two-job limit and uses the configured minimum
shard and job sizes. With 128 FFT lanes and a 64 B original tail,
the first job's lane allocation falls from 8 MiB to 6 MiB, while
the second job can retain about 2 MiB of lane storage in its cache.

Native release probes compared against `da3090f4` with SIMD enabled,
using `reconstruct_some` to recover two data shards in reusable
`ShardSlot` destinations and check the recovered bytes. Both hosts
used dedicated Rayon pools and ABBA/BAAB ordering with a 5%
same-side elapsed and process CPU drift limit. Linux x86_64 used
Rust 1.100.0 with affinity to eight logical CPUs. macOS ARM64 used
Rust 1.100.1.

| GF16 recovery, two workers | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: |
| 64+4, 64 KiB + 64 B | −24.63% to −22.88% | −24.76% to −24.52% |
| 64+4, 72 KiB | −25.42% to −22.77% | −23.52% to −23.32% |
| 64+4, 96 KiB | −0.34% to +0.41% | −0.03% to +0.37% |
| 32+4, 64 KiB + 64 B | −29.76% to −27.73% | −1.99% to +1.23% |

Across 64 warmed operations at 64+4 and 64 KiB + 64 B, requested
allocation bytes per call fell from 8.19 to 6.17 MiB on Linux and
from 8.13 to 6.13 MiB on macOS. At 32+4, Linux's full workspace and
conversion scratch together exceed the budget. After splitting,
the workspaces fit and the probe's allocation total fell from
4.19 to 0.13 MiB per call. macOS ARM64 already fit that layout's
full workspace and requested 0.13 MiB per call in both builds.

The 64+4 serial control stayed within 0.21% of baseline elapsed time
on both hosts. With four workers on Linux, the 64 KiB + 64 B case
improved by 23.63%–24.21%. The macOS four-worker runs exceeded the
drift limit. With a 64 B minimum per job, qualifying two-worker runs
improved by 23.61%–23.91% on Linux and 25.13% on macOS.

Independent Linux retests confirmed elapsed reductions of 24.63%
at 64 KiB + 64 B and 23.00% at 72 KiB. Each retest had one
qualifying comparison. The other comparisons exceeded the drift limit.

Both native builds passed SIMD-enabled `std` and `no_std` recovery
and alignment regressions. The `std` workspace regression checked
the allocation thresholds and every recovered shard. Both hosts
matched published 9.0.0 parity bytes and cross-decoded in both
directions across 200 configurations. macOS passed workspace tests
with the fuzz package excluded, Clippy, and rustdoc. Linux passed
138 diagnostic unit tests.

## Use a third worker for wide GF16 FFT recovery

With 128 FFT lanes and a shard length above 64 KiB and up to
96 KiB, the decoder first checks whether the 48 KiB split can keep
the second workspace within the thread cache budget. If that split
exceeds the budget, the scheduler uses 32 KiB boundaries. A
96 KiB shard can then use three 32 KiB jobs when the worker and
minimum-job limits permit it. At 88 KiB the jobs cover 32, 32 and
24 KiB. With a two-worker cap and default sizing, the scheduler
groups the first two chunks into a single 64 KiB job.

Native release probes compared against `bd93ac6d` with SIMD enabled.
Three Rayon workers recovered two data shards through `reconstruct_some`
with reusable `ShardSlot` destinations and checked recovered bytes.
Linux x86_64 used Rust 1.100.0 with affinity to eight logical CPUs.
macOS ARM64 used Rust 1.100.1. ABBA and BAAB comparisons required
at most 5% same-side drift in both elapsed and process CPU time.

| 64+4 GF16 recovery | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: |
| 88 KiB, three workers | −47.71% to −45.37% | −46.55% to −46.44% |
| 96 KiB, three workers | −46.92% to −46.58% | −45.96% to −45.63% |
| 96 KiB, two workers | −0.44% (one qualifying run) | −0.13% to −0.04% |
| 72 KiB, three workers | +0.50% to +1.27% | −0.73% to +1.35% |

At 96 KiB with three workers, process CPU time increased 3.96%–4.62%
on Linux and 4.77%–5.18% on macOS. At a 32 KiB
job minimum, elapsed time fell 46.38%–48.53% on Linux and
43.88%–46.04% on macOS. Raising the minimum to 32 KiB + 64 B
prevented the three-way split and produced a qualifying +1.11%
Linux change and +0.47% to +2.52% macOS changes.

Across 64 warmed operations at 96 KiB with three workers, requested
allocation bytes per call fell from 8.19 to 0.19 MiB on macOS. Each
32 KiB workspace fits the cache with fused ARM64 conversion.
Linux requested 12.28 MiB per call in both builds, with allocation
requests increasing from seven to nine. Linux conversion scratch
puts each 128-lane 32 KiB workspace over the 4 MiB cache budget.
At 88 KiB, requested bytes changed from 8.17 to 0.39 MiB on macOS
and from 8.24 to 8.28 MiB on Linux.

Both comparison orders qualified in the independent Linux retest.
Elapsed time fell 46.58%–46.92% at 96 KiB and 45.55%–47.33% at
88 KiB. One initial 96 KiB comparison exceeded the drift limit.

Both native builds passed SIMD-enabled `std` and `no_std` recovery
and alignment regressions. The allocation regression checked
workspace thresholds and recovered bytes with two and three jobs.
Both hosts matched published 9.0.0 parity bytes and cross-decoded
in both directions across 200 configurations. macOS passed the
workspace suite with the fuzz package excluded, Clippy and rustdoc.
Linux passed 138 diagnostic unit tests.

## Reuse GF16 work at the x86 cache limit

At runtime, x86_64 GF16 decoding with AVX2 or SSSE3 uses fused input
and output conversion. The work cache now counts just the FFT
workspace on that path. The portable conversion path still allocates
scratch and charges it to the cache. The task split remains fixed
across CPU dispatch choices. A 128-lane workspace for a 32 KiB
job occupies exactly 4 MiB and can now be reused on fused x86_64
just as on little-endian ARM64.

Native release probes compared against `b8c82937` with SIMD enabled.
They recovered two data shards through `reconstruct_some` using
dedicated Rayon pools and reusable `ShardSlot` destinations, then
checked the recovered bytes. Linux x86_64 used Rust 1.100.0 with
affinity to eight logical CPUs. macOS ARM64 used Rust 1.100.1.
Allocation totals are per call over 64 warmed calls, including all
worker allocation and reallocation requests.

| GF16 recovery | Linux requested MiB per call | macOS requested MiB per call |
| --- | ---: | ---: |
| 64+4, 96 KiB, three workers | 12.28 → 0.19 | 0.19 → 0.19 |
| 64+4, 88 KiB, three workers | 8.24 → 0.28 | 0.17 → 0.17 (retests) |
| 64+4, 96 KiB, two workers | 12.28 → 8.19 | 8.19 → 8.19 |
| 32+4, 64 KiB, serial | 4.19 → 0.13 | 0.13 → 0.13 |

On Linux at 96 KiB with three workers, allocation requests fell
from nine to three and the requested bytes fell by 98.46%. An
independent run reproduced both totals. The macOS 88 KiB case had
one initial sample with higher allocation requests. Three independent
retests requested 181,380 bytes per call in each build.

ABBA and BAAB elapsed comparisons used a 5% same-side elapsed and
process CPU drift limit. Across qualifying Linux runs and retests,
elapsed time fell by 1.12%–3.73% at 96 KiB with three workers and
by 2.13%–4.56% for the 64 KiB serial case. The 32+4 parallel tail
control ranged from −0.85% to +4.71%. On macOS, the qualifying
96 KiB three-worker results ranged from −0.33% to −0.02%.

Both native builds passed SIMD-enabled `std` and `no_std` recovery
and alignment regressions, including the `std` workspace resource
regression. They matched published 9.0.0 parity bytes and passed
bidirectional cross-decoding across 200 configurations. macOS passed
the workspace suite with the fuzz package excluded, Clippy, and
rustdoc. Linux passed 138 diagnostic unit tests.

## Reuse GF16 work across nearby chunk lengths

The GF16 decoder can reuse a thread's cached allocation when a
chunk has the same FFT lane count and needs 75%–100% of the
allocation's per-lane capacity. It sets the lane stride to the
requested length and initializes the lanes for that decode. For
128 lanes, alternating 24 KiB and 32 KiB chunks can retain one
4 MiB allocation. The diagnostic ledger records the retained
capacity and the current lane stride.

Native release probes compared against `cdd2fb5c` with SIMD enabled.
Each serial probe alternated two shard lengths, recovered two data
shards with `reconstruct_some` in reusable `ShardSlot` destinations,
and checked recovered bytes at both lengths. The parallel controls
used dedicated three-worker Rayon pools at fixed shard lengths.
Linux x86_64 used Rust 1.100.0 with affinity to eight logical CPUs.
macOS ARM64 used Rust 1.100.1. ABBA and BAAB comparisons required
at most 5% same-side drift in both elapsed and process CPU time.

| GF16 serial recovery | Requested MiB per call, both hosts | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: | ---: |
| 64+4, alternate 24 and 32 KiB | 3.56 → 0.06 | −6.01% to −3.87% | −2.33% to −1.60% |
| 32+4, alternate 48 and 64 KiB | 3.61 → 0.11 | −5.59% to −2.92% | −2.21% to −1.61% |
| 64+4, alternate 16 and 32 KiB | 3.05 → 3.05 | −0.20% to +0.58% | −0.80% to −0.11% |

Allocation totals are per operation over 64 warmed calls, including
worker allocation and reallocation requests. At 64+4 with three
workers, elapsed time fell by 0.95%–1.01% on Linux and
1.49%–1.52% on macOS at 88 KiB. The 96 KiB control changed by
−1.13% to −0.13% on Linux and −0.38% to −0.01% on macOS.

For each of the 24/32 KiB and 48/64 KiB workloads, all four timing
comparisons on each host met the drift limit. Both hosts
reproduced the 24/32 KiB allocation counts, from 3,728,516 to
58,500 bytes and from four to three requests per recovery call.

Both native builds passed SIMD-enabled `std` and `no_std` recovery
and alignment regressions. Tests verified the adjusted lane stride
and exact recovery after alternating chunk lengths. Both hosts
matched published 9.0.0 parity bytes and cross-decoded in both
directions across 200 configurations. macOS passed workspace tests
with the fuzz package excluded, Clippy and rustdoc. Linux passed
138 diagnostic unit tests.

## Reuse GF16 work across FFT layouts

The decoder can change both the lane count and the lane stride
of a cached FFT allocation. The requested layout must occupy
75%–100% of the backing capacity. When conversion scratch is
required, its existing length must also cover the new stride.
The decoder initializes the active layout before reading it.
The thread cache accounts for the full retained allocation.

Native release probes compared against `58dcedca` with SIMD enabled.
A serial probe alternated two codecs and shard lengths, recovered
two data shards per call via `reconstruct_some`, and checked all
recovered bytes. The two matching-capacity cases alternate 64 and
128 FFT lanes. Linux x86_64 used Rust 1.100.0 with affinity to eight
logical CPUs. macOS ARM64 used Rust 1.100.1. Both hosts ran ABBA
and BAAB with a 5% same-side elapsed and process CPU drift limit.

| Alternating GF16 layouts | Requested bytes per operation, each host | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: | ---: |
| 32+4 at 64 KiB, 64+4 at 32 KiB | 4,293,492 → 99,188 | −66.01% to −65.47% | −2.37% to +2.56% |
| 32+4 at 48 KiB, 64+4 at 24 KiB | 3,220,340 → 74,612 | −65.66% to −65.23% | −2.21% to −0.75% |
| 32+4 at 64 KiB, 64+4 at 16 KiB | 3,228,532 → 3,228,532 | −0.40% to +4.01% | −0.39% to +0.13% |

Allocation totals cover 64 warmed operations. Each matching-capacity
case saved one allocation per call. The 64+4 parallel 88 KiB control
stayed within 0.93% of baseline elapsed time on both platforms.
The Linux 4 MiB case had one initial comparison that exceeded the
drift limit.

Independent retests on both hosts reproduced the 4 MiB allocation
totals. Of the two Linux comparisons per layout, both qualified at
4 MiB and one qualified at 3 MiB. Linux elapsed time fell by
65.57%–66.01% at 4 MiB and 65.66% in the qualifying 3 MiB run.
The macOS retest changed by −1.61% to −0.13% at 4 MiB and
by −2.21% to −1.73% at 3 MiB.

Both native builds passed SIMD-enabled `std` and `no_std`
recovery and alignment regressions. The workspace tests checked
the same allocation across lane-count changes and exact recovery
after alternating layouts. Both hosts matched published 9.0.0
parity bytes and cross-decoded in both directions across 200
configurations. macOS passed workspace tests with the fuzz package
excluded, Clippy and rustdoc. Linux passed 138 diagnostic unit tests.

## Reuse Leopard recovery staging on the calling thread

The generic GF8 and GF16 recovery path can reuse one staging
allocation per calling thread in `std` builds, with a capacity
limit of 128 KiB. Each operation owns its vector through decoding
and publication, and clears the requested range before reuse.
A nested operation receives a separate buffer. Oversized requests
allocate their own staging, and the existing x86_64 inline paths
continue to handle eligible small shapes.

Native GF16 release probes compared against `6c147af9` with SIMD
enabled on Linux x86_64 and macOS ARM64. They used serial
`reconstruct_some` calls with reusable `ShardSlot` destinations and
checked restored bytes. Allocation totals cover 64 warmed calls,
with one allocation removed in each case that previously used a
heap staging buffer within the limit.

| GF16 recovery | Linux bytes per call | macOS bytes per call |
| --- | ---: | ---: |
| 16+4, two targets, 4 KiB | 8,192 → 0 | 8,192 → 0 |
| 16+4, four targets, 16 KiB | 65,536 → 0 | 65,536 → 0 |
| 16+4, two targets, 64 KiB | 131,072 → 0 | 131,072 → 0 |
| 16+4, two targets, 64 KiB + 64 B | 131,200 → 131,200 | 131,200 → 131,200 |
| 4+2, two targets, 64 B | 0 → 0 | 128 → 0 |

ABBA and BAAB comparisons required at most 5% same-side elapsed
and process CPU drift. Linux used Rust 1.100.0 with affinity to
eight logical CPUs. macOS used Rust 1.100.1. In the initial runs
for 16+4 and four 16 KiB targets, elapsed change ranged from
−0.53% to −0.11% on Linux and −0.58% to +0.03% on macOS.

Independent retests reproduced the 128 KiB staging allocation
reduction on both hosts. Across the initial run and retest, elapsed
change for two 64 KiB targets ranged from −1.16% to +2.94% on
Linux and +0.01% to +0.48% on macOS. For two 4 KiB targets, it
ranged from −3.86% to +0.74% on Linux and −0.59% to +2.23% on
macOS.

Both native builds passed SIMD-enabled `std` and `no_std`
recovery and alignment regressions. The `std` suites verified
zeroing and nested leases, fallible destination publication,
the staging size limit, warm cache retention, and direct
`Option` recovery. Both hosts matched published 9.0.0 parity
bytes and passed bidirectional cross-decoding across 200
configurations. macOS passed workspace tests with the fuzz
package excluded, Clippy and rustdoc. Linux passed 138
diagnostic unit tests.

## Parallelize GF16 single-parity encoding

`encode_par` and `encode_sep_par` use the GF16 recovery XOR
scheduler for one parity shard. Rayon jobs receive disjoint
ranges of the parity output and read the corresponding data
ranges. The job cap and minimum shard and job sizes come from
the codec options. The 16+1 short-tail layout uses the same two-job
split as recovery. The serial API still supports the same encoding
algorithm and byte layout.

Native release probes compared `encode_par` against `3f4cc32c`
with SIMD enabled. The probes used dedicated Rayon pools and
checked parity bytes against serial encoding. Allocation counts
cover 64 warmed calls. Linux x86_64 used Rust 1.100.0 with affinity
to eight logical CPUs. macOS ARM64 used Rust 1.100.1. ABBA and BAAB
comparisons required at most 5% same-side drift in elapsed and
process CPU time.

| GF16 encoding case | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: |
| 16+1, 1 MiB, four workers | −72.53% to −71.21% | −67.89% to −65.28% |
| 8+1, 256 KiB, four workers | −71.59% to −69.99% | −68.39% to −67.69% |
| 16+1, 256 KiB, four workers | baseline drift | −69.61% to −69.44% |
| 16+1, 64 KiB + 64 B, two workers | −27.67% (one qualifying run) | −18.02% to −15.66% |

The measured hot calls used zero Rust heap allocations on either
platform. For 16+1 at 1 MiB with four workers, process CPU time
rose by 9.87%–15.03% on Linux and by 27.82%–37.23% on macOS.
The short-tail case had higher relative CPU overhead.
The 1 MiB control with the job limit set to one stayed within
1.50% of baseline elapsed time in qualifying runs. With a 192 KiB
minimum job size at 256 KiB, macOS elapsed time ranged from
−0.78% to +0.30%. The Linux run for that control exceeded the
baseline drift limit.

Independent 1 MiB retests had one qualifying comparison on each
platform, with elapsed time down 72.53% on Linux and 67.89% on
macOS. Both Linux 8+1 retest comparisons qualified, with elapsed
time down 70.17%–70.29%. The macOS 16+1 256 KiB retest comparisons
exceeded the drift limit.

Both native builds passed SIMD-enabled `std` and `no_std`
recovery and alignment regressions. In `std`, the single-parity
tests matched the parallel output to an independent XOR reference.
Both hosts matched published 9.0.0 parity bytes and passed
bidirectional cross-decoding across 200 configurations. macOS
passed workspace tests with the fuzz package excluded, Clippy,
and rustdoc. Linux passed 138 diagnostic unit tests.

## Tile eight-input parallel XOR on AArch64

On AArch64, an eight-input GF16 XOR job with a 64 KiB output
runs the existing one-pass eight-input kernel on four 16 KiB
tiles. Both single-parity encoding and recovery use the
scheduler. The tiles run inside the same Rayon job and use
the corresponding input offsets.

Native release probes compared `encode_par` against `88772cfd`
with SIMD enabled, four Rayon workers, and byte-for-byte parity
checks against serial encoding. ABBA and BAAB comparisons
required at most 5% same-side drift in elapsed and process CPU
time. Linux x86_64 used Rust 1.100.0 with affinity to eight logical
CPUs. macOS ARM64 used Rust 1.100.1.

In the initial final-version 8+1, 256 KiB comparisons, macOS
elapsed time fell by 0.93%–3.84% and process CPU time by
1.78%–4.03%. The qualifying Linux control changed by +0.69%
in both metrics. Both architectures used zero Rust heap
allocations per operation across 64 warmed calls.

An earlier candidate tiled longer jobs as well. macOS 8+1 at
1 MiB took 15.71%–16.74% longer in that trial. With the final
64 KiB job restriction, the initial 1 MiB macOS control changed
by +0.03% to +1.13%.

An independent macOS retest reproduced the 256 KiB improvement,
with elapsed time down 2.09%–4.27% and process CPU time down
2.46%–4.15%. The independent 1 MiB macOS control ranged from
−0.04% to +1.30% elapsed. A qualifying Linux 256 KiB retest
changed by +1.90% elapsed and +1.91% process CPU time.

Both native builds passed SIMD-enabled `std` and `no_std`
recovery and alignment regressions. The single-parity tests
covered parallel encoding at 256 KiB and data and parity
recovery at 128 KiB. Both hosts matched published 9.0.0 parity
bytes and completed bidirectional cross-decoding across 200
configurations. macOS passed workspace tests with the fuzz
package excluded, Clippy and rustdoc. Linux passed 138
diagnostic unit tests.

## Balance eight-input XOR tail jobs on x86_64

For 8+1 GF16 shards above 64 KiB and up to 80 KiB on x86_64,
the shared single-parity scheduler rounds half the shard length
up to the next 64-byte boundary. With two workers, a 64 KiB + 64 B
shard is split into 32 KiB + 64 B and 32 KiB. Each job writes its
own range. The scheduler applies the configured job limit and
minimum shard and job sizes.

Native release probes compared `encode_par` against `f9109134`
with SIMD enabled. Both hosts used a dedicated two-worker Rayon
pool and compared parity bytes against serial encoding. Linux
x86_64 used Rust 1.100.0 and pinned each process to two logical
CPUs. macOS ARM64 used Rust 1.100.1. The probes used ABBA and BAAB,
with a 5% same-side drift limit for elapsed and process CPU time.

An earlier sixteen-input, single-pass XOR candidate increased
Linux elapsed time by 58.07% in a qualifying 1 MiB comparison.
A broader eight-input scheduling trial improved the 64 KiB +
64 B shape but increased elapsed time by 2.10% in a qualifying
96 KiB comparison. The final scheduler targets tails of at
most 16 KiB.

| 8+1 GF16 encoding, two workers | Linux elapsed change | Linux process CPU change | macOS elapsed change |
| --- | ---: | ---: | ---: |
| 64 KiB + 64 B | −11.20% to −9.86% | −11.20% to −9.87% | −1.02% to +2.85% |
| 64 KiB + 64 B, 64 B minimum per job | −15.97% to −14.69% | −15.95% to −14.69% | — |
| 96 KiB control | −1.10% to −0.96% | −1.04% to −1.01% | −0.17% to +0.89% |

Both comparison orders qualified for each reported result with
the final candidate. The macOS 64 KiB + 64 B control ranged from
−0.05% to +0.72% in process CPU time.
Both hosts recorded zero Rust heap allocations per call in the
64 KiB + 64 B case over 64 warmed operations.

Both native builds passed SIMD-enabled `std` and `no_std`
recovery and alignment tests. The single-parity regression
covered parallel encoding and reconstruction at the short-tail
boundary. Both hosts matched published 9.0.0 parity bytes and
cross-decoded in both directions across 200 configurations.
macOS passed workspace tests with the fuzz package excluded,
Clippy, and rustdoc. Linux passed 138 diagnostic unit tests.

## Parallelize multi-parity GF16 encoding

The `std` GF16 parallel encoding APIs now schedule independent
64 KiB FFT chunks for layouts with up to 64 data shards and
2–16 parity shards. Each job borrows the input ranges and writes
its own parity ranges. The default minimum shard size is 256 KiB.
The codec's configured job cap and minimum shard and job sizes
govern scheduling. The parity limit keeps each full FFT
workspace within the existing per-thread cache budget.

Native release probes compared `encode_par` against `ca5683d7`
with SIMD enabled. The probes checked every parity byte against
serial encoding. Linux x86_64 used Rust 1.100.0 with affinity to
eight logical CPUs. macOS ARM64 used Rust 1.100.1. ABBA and
BAAB comparisons required at most 5% same-side elapsed and
process CPU drift.

| GF16 encoding with a four-worker pool | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: |
| 16+4, 1 MiB | −72.92% to −71.60% | −74.08% to −73.22% |
| 10+4, 256 KiB | −72.37% to −72.00% | −74.10% to −73.81% |
| 32+8, 1 MiB | −72.34% (one qualifying run) | −73.27% to −72.82% |
| 16+4, 256 KiB + 64 B | −47.01% (one qualifying run) | −48.04% to −47.98% |

For 16+4 at 1 MiB, process CPU time rose 8.28%–13.26% on Linux
and 3.26%–5.89% on macOS. Across 64 warmed calls,
16+4 and 10+4 used zero Rust heap allocations per operation on
both hosts. The 32+8 case used two temporary job-view allocations
totaling 640 bytes per call. The 128 KiB and one-job controls
stayed within 1.25% of baseline elapsed time on both hosts.

Both comparison orders qualified in the independent 16+4 and
10+4 retests on both hosts. The retests confirmed the elapsed-time
reductions for 1 MiB and 256 KiB shards.

Both native builds passed SIMD-enabled `std` and `no_std`
recovery and alignment regressions. The new parallel encoding
test matched serial parity for short tails, job limits, and
custom minimum shard and job sizes. Both hosts matched
published 9.0.0 parity bytes and cross-decoded in both
directions across 200 configurations. macOS passed workspace
tests with the fuzz package excluded, Clippy, and rustdoc.
Linux passed 138 diagnostic unit tests.

## Balance parallel GF16 FFT encoding with short tails

When a shard contains at least two complete FFT blocks and the
full blocks divide evenly across the available jobs, the GF16
multi-parity encoder schedules at least one complete block per
job. The last job also processes the short tail. At 256 KiB +
64 B with four workers, the ranges become 64 KiB, 64 KiB,
64 KiB and 64 KiB + 64 B. Higher configured job minima still
apply.

Native release probes compared `encode_par` against `24eceb7f`
with SIMD enabled, using a dedicated four-worker Rayon pool
and checking the parity bytes against serial encoding. Linux
x86_64 used Rust 1.100.0 with affinity to eight logical CPUs.
macOS ARM64 used Rust 1.100.1. ABBA and BAAB comparisons
required at most 5% same-side drift in elapsed and process CPU
time.

| 16+4 GF16 encoding | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: |
| 256 KiB + 64 B | −48.64% to −47.55% | −48.71% to −48.49% |
| 320 KiB + 64 B, uneven full-block control | −0.61% to +0.19% | −0.16% to +0.51% |
| 512 KiB + 64 B | −33.11% to −28.57% | −33.07% to −32.47% |
| 1 MiB + 64 B | −20.27% to −18.14% | −17.88% to −16.92% |
| 256 KiB + 64 B, 128 KiB job minimum | +0.04% to +0.30% | −0.11% to +1.20% |

For the 256 KiB + 64 B case, process CPU time fell
9.68%–11.26% on Linux and 2.09%–2.14% on macOS. Both hosts
measured zero Rust allocation requests over 64 warmed calls.

A broader candidate also redistributed uneven full-block counts.
For 320 KiB + 64 B, Linux process CPU time increased by
7.28%–9.13% with little elapsed change. The final candidate
uses the tail-aware grouping when the full blocks divide evenly.

Both orders qualified in the independent Linux retest at
256 KiB + 64 B and 512 KiB + 64 B. The 256 KiB case fell by
48.14%–48.68% in elapsed time. On macOS, both orders qualified
in the 512 KiB and 1 MiB retests after the initial longer-shard
comparisons exceeded the drift limit.

Both native builds passed SIMD-enabled `std` and `no_std`
recovery and alignment tests. The parallel encoding regression
matched serial parity for evenly and unevenly divisible blocks,
short tails, and configured job limits. Both hosts matched
published 9.0.0 parity bytes and cross-decoded in both directions
across 200 configurations. macOS passed workspace tests with the
fuzz package excluded, Clippy and rustdoc. Linux passed 138
diagnostic unit tests.

## Inline parallel views for eight Leopard outputs

The parallel Leopard scheduler stores eight remaining shard views
and 32 output slices inline with its four job ranges. Four jobs
each writing eight destinations fit within this storage. The same
scheduler prepares views for GF16 parallel encoding and Leopard
recovery. Larger view tables can still use heap storage sized to
the actual number of groups.

Native GF16 `encode_par` probes compared against `af5e06fc`
with SIMD enabled and checked every parity shard against serial
encoding. Linux x86_64 used Rust 1.100.0 with affinity to eight
logical CPUs. macOS ARM64 used Rust 1.100.1. ABBA and BAAB
comparisons required at most 5% same-side drift in elapsed and
process CPU time.

| GF16 encoding workload | Requests per call, both hosts | Requested bytes per call, both hosts |
| --- | ---: | ---: |
| 32+8, 1 MiB, four workers | 2 → 0 | 640 → 0 |
| 16+8, 256 KiB + 64 B, four workers | 2 → 0 | 640 → 0 |
| 16+8, 256 KiB, two workers | 1 → 0 | 128 → 0 |
| 16+4, 1 MiB, four workers | 0 → 0 | 0 → 0 |
| 32+16, 256 KiB, four workers | 2 → 2 | 1,280 → 1,280 |

Allocation totals cover 64 warmed calls. An independent Linux
retest reproduced the 32+8 allocation count. In qualifying
comparisons, elapsed time for 32+8 at 1 MiB ranged from −5.45%
to +0.37% on Linux and from −1.00% to +3.74% on macOS. The
four- and sixteen-output controls stayed within 0.92% of
baseline elapsed time on both hosts.

The macOS 256 KiB + 64 B case had a qualifying +8.45% elapsed
sample. In a separate run after the workspace tests finished,
both comparisons qualified and elapsed change ranged from
−0.38% to +0.83%. In that run, 32+8 at 1 MiB ranged from
−0.52% to −0.35%.

Both native builds passed SIMD-enabled `std` and `no_std`
recovery and alignment regressions. The warm four-worker encoding
test checked parity bytes and zero allocation requests on the
calling thread. Both hosts matched published 9.0.0 parity bytes
and cross-decoded in both directions across 200 configurations.
macOS passed workspace tests with the fuzz package excluded,
Clippy, and rustdoc. Linux passed 138 diagnostic unit tests.

## Parallelize GF16 multi-parity verification

The GF16 multi-parity paths in `verify_par`,
`verify_with_buffer_par`, and `verify_with_workspace_par` reuse
the parallel encoder with its layout, size and job limits.
The ordinary parallel API uses one contiguous scratch allocation.
The caller-buffer and workspace APIs write each regenerated
parity shard before comparing with the supplied parity.

Native release probes compared against `68769ff1` with SIMD enabled.
They verified shards encoded through the serial API and checked
that corrupted parity was rejected. Linux x86_64 used Rust
1.100.0 with affinity to eight logical CPUs. macOS ARM64
used Rust 1.100.1. ABBA and BAAB comparisons required at most
5% same-side drift in elapsed and process CPU time. Each probe
used a four-worker Rayon pool. The one-job control set the codec
job limit to one.

| 16+4 at 1 MiB, four workers | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: |
| `verify_par` | −83.24% to −82.78% | −67.51% to −66.05% |
| `verify_with_workspace_par` | −67.48% to −67.42% | −69.17% to −67.03% |

Across 64 warmed operations on each host, ordinary verification
went from five allocations to one and from 4,194,400 to
4,194,304 requested bytes per call. The reused-workspace path
made zero allocation requests. For the qualifying workspace
comparisons, process CPU time increased by 11.24%–12.57% on Linux
and 6.22%–13.70% on macOS. Ordinary verification used
44.81%–46.13% less process CPU time on Linux and 7.00%–11.47%
more on macOS.

An earlier single-parity trial increased macOS process CPU time
by 133.60% for an 8+1, 256 KiB verification. The final dispatch
targets multi-parity layouts. The single-parity control changed
by +0.82% in the qualifying Linux comparison and ranged from
−1.06% to +1.01% on macOS.

The independent 1 MiB retest reproduced both elapsed-time
reductions. One comparison order qualified per Linux workload,
and both orders qualified on macOS.

Both native builds passed SIMD-enabled `std` and `no_std`
recovery and alignment regressions. The parallel verification
test checked valid and corrupted parity through all three APIs
and verified the caller's scratch contents after a mismatch
or validation error. Both hosts matched published 9.0.0 parity
bytes and cross-decoded in both directions across 200 configurations.
macOS passed workspace tests with the fuzz package excluded,
Clippy and rustdoc. Linux passed 138 diagnostic unit tests.

## Compare large GF16 parity shards in parallel

For GF16 multi-parity shards of at least 1 MiB, the parallel
verification APIs can compare regenerated parity across Rayon
jobs. All parity outputs are regenerated before any comparison.
This preserves the contents written to caller scratch when the
input parity is corrupt. The comparison respects the configured
task limit and minimum shard and job sizes.

Native release probes compared `verify_with_workspace_par` against
`d16a3799` using SIMD, dedicated Rayon pools and preallocated
workspace. Each probe verified valid parity and rejected a
corrupted parity shard. Linux x86_64 used Rust 1.100.0 with affinity
to eight logical CPUs. macOS ARM64 used Rust 1.100.1. ABBA and BAAB
comparisons required at most 5% same-side drift in elapsed and
process CPU time.

| Workspace verification, four workers | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: |
| 16+4, 1 MiB | −19.75% to −19.11% | −9.04% to −8.42% |
| 16+4, 2 MiB | −12.77% to −11.32% | comparisons exceeded drift limit |
| 32+8, 1 MiB | −5.76% to −5.49% | −6.06% to −5.44% |

For 16+4 at 1 MiB, process CPU time fell by 5.07%–6.40%
on Linux and rose by 4.59%–5.09% on macOS. The small-shard
and one-job controls stayed within 1.43% of baseline elapsed
time in qualifying comparisons. The measured hot workspace
calls made zero Rust heap allocation requests.

Independent 1 MiB retests reproduced the 16+4 elapsed-time
reduction on both hosts, with one comparison qualifying per
host. The macOS 32+8 retest pairs exceeded the drift limit.

Both native builds passed SIMD-enabled `std` and `no_std`
regressions and the large-shard corruption test. The test
checks that caller scratch contains all regenerated outputs
after a mismatch. Both hosts matched published 9.0.0 parity
bytes and cross-decoded in both directions across 200
configurations. macOS passed workspace tests with the fuzz
package excluded, Clippy and rustdoc. Linux passed 138
diagnostic unit tests.

## Bound GF16 parallel verify scratch by striping

For GF16 layouts with up to 64 data shards and 2–16 parity shards,
ordinary `verify_par` can process shards of at least 2 MiB as
1 MiB stripes. Each stripe uses the same contiguous scratch
allocation, including for a short final stripe. The path checks
every stripe before returning a mismatch and uses whole-shard
verification when striping would constrain the configured jobs or
violate the shard or job minimum. Caller-supplied scratch APIs
continue to regenerate complete parity shards.

Native release probes compared `verify_par` against `17c98de3`
with SIMD enabled. The probes used a four-worker Rayon pool
and verified both valid and corrupted parity. Linux x86_64
used Rust 1.100.0 with affinity to eight logical CPUs. macOS
ARM64 used Rust 1.100.1. ABBA and BAAB comparisons required
at most 5% same-side drift in elapsed and process CPU time.

| GF16 ordinary verification | Requested scratch per call, both hosts | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: | ---: |
| 16+4, 2 MiB | 8 MiB → 4 MiB | −16.24% to −11.25% | baseline drift |
| 16+4, 4 MiB | 16 MiB → 4 MiB | −17.22% (one qualifying run) | −4.42% to −2.76% |
| 10+4, 2 MiB + 64 B | 8,388,864 B → 4,194,304 B | −20.84% to −20.77% | +1.20% (one qualifying run) |
| 16+4, 1 MiB | 4 MiB → 4 MiB | — | — |

Allocation totals cover 64 warmed calls. The 4 MiB row uses the
final fixed-width slice implementation. The timings for the 2 MiB
cases were collected before that slice refactor. The 4 MiB case
used one allocation per call on both platforms, with the allocation
size reduced by 75%. In the final comparisons, Linux process CPU
time fell by 8.10% and macOS ranged from −0.25% to +0.34%. One
macOS comparison before the slice refactor showed +3.93% elapsed
and +8.45% CPU time.
The caller-workspace control made no allocation requests on
either platform.

Both native builds passed SIMD-enabled `std` and `no_std`
recovery and alignment regressions. The verification regression
checked the scratch bound, a configured whole-shard fallback,
and corruption in the last stripe. Both hosts matched published
9.0.0 parity bytes and cross-decoded in both directions across
200 configurations. macOS passed workspace tests with the fuzz
package excluded, Clippy and rustdoc. Linux passed 138
diagnostic unit tests.

## Skip later GF16 FFT work after a parity mismatch

Striped GF16 `verify_par` regenerates parity until it finds a
mismatch. It validates the remaining stripes' input and scratch
byte views through the same encoding preparation routine. This
preserves later validation errors. Verification APIs with
caller-owned scratch regenerate all parity for the caller.

Native release probes compared against `ddc346f3` with SIMD
enabled and four Rayon workers. Linux x86_64 used Rust 1.100.0
with affinity to eight logical CPUs. macOS ARM64 used Rust 1.100.1.
ABBA and BAAB comparisons required at most 5% same-side drift in
elapsed and process CPU time. The macOS retest used 1 s of warmup
and 2 s of measurement per sample.

| 16+4 GF16 verification | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: |
| 4 MiB, first-stripe mismatch | −83.24% to −83.02% | −76.40% (one qualifying run) |
| 8 MiB, first-stripe mismatch | −92.22% to −92.09% | baseline drift |
| 4 MiB, last-stripe mismatch | −0.04% to +0.25% | baseline drift |
| 4 MiB, valid | −0.05% to +0.94% | drift limit exceeded |

The first-stripe 4 MiB case reduced process CPU time by
83.58%–83.82% on Linux and 77.01% in the qualifying macOS run.
Both builds requested one 4 MiB scratch allocation per call.

Both native builds passed SIMD-enabled `std` and `no_std`
regressions. The striped verification test returns the later
custom-field byte-view error even after an earlier parity
mismatch. Both hosts matched published 9.0.0 parity bytes and
cross-decoded in both directions across 200 configurations.
macOS passed workspace tests with the fuzz package excluded,
Clippy, and rustdoc. Linux passed 138 diagnostic unit tests.

## Bound GF16 single-parity verify scratch

For a Leopard GF16 layout with one parity shard and at most 32
data shards, `verify_par` uses one 256 KiB parity buffer when the
shard length is aligned to 64 bytes and reaches 4 MiB. It
regenerates and compares XOR parity by stripe. After a mismatch
it validates the remaining byte views and skips their XOR work.

Native release probes compared against `6c0e765e` with SIMD
enabled. The serial encoder generated the fixtures before timing.
The mismatch cases changed the first or last parity byte. Each
probe warmed up for one second, then measured at least two
seconds and checked every verification result.
Linux x86_64 used Rust 1.100.0 with affinity to eight logical
CPUs. macOS ARM64 used Rust 1.100.1. The probes ran in a
four-worker Rayon pool. Single-parity verification runs serially
within the calling worker. ABBA and BAAB comparisons required
at most 5% same-side drift in elapsed and process CPU time.

| 4 MiB shards | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: |
| 16+1, valid | −7.62% to −3.22% | −2.04% |
| 16+1, first-stripe mismatch | −97.10% | −94.95% to −94.78% |
| 16+1, last-stripe mismatch | −8.05% to −7.45% | −0.91% |
| 8+1, valid | Drift exceeded limit | Drift exceeded limit |

For the qualifying first-stripe comparisons, process CPU time
fell by 97.10% on Linux and by 94.78%–94.95% on macOS. For
16+1, all three verification cases went from two allocations
and 4,194,328 requested bytes per call to one allocation and
262,144 bytes across 64 warmed calls on each platform.

## Reduce Leopard verify scratch allocations

Leopard `verify` uses one contiguous buffer for regenerated
parity. Single-parity verification uses a fixed array for a
64-byte shard and one heap buffer for larger shards. Multi-parity
verification stores up to eight mutable shard views inline.
The same scratch policy applies when `verify_par` uses the
whole-shard GF8 or single-parity GF16 verifier.

Native release probes compared against `34f132ec` with SIMD
enabled and one codec job. Linux x86_64 used Rust 1.100.0 and
affinity to eight logical CPUs. macOS ARM64 used Rust 1.100.1.
The serial encoder generated the fixtures. Each probe checked
valid parity and rejection of a flipped final parity byte, then
warmed up for 400 ms and measured at least 1.2 seconds of valid
verification. ABBA and BAAB comparisons required at most 5%
same-side drift in elapsed and process CPU time.

| Family and shard layout | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: |
| GF16 8+1, 64 B | −30.41% | −33.60% to −31.15% |
| GF16 8+1, 1 KiB, `verify_par` | −8.62% to −6.16% | −4.59% to −2.36% |
| GF16 8+1, 4 KiB | −5.54% to −2.47% | −2.94% to +1.03% |
| GF8 8+2, 1 KiB | −6.25% to −0.65% | +0.09% |
| GF8 8+2, 8 KiB | −3.91% to −2.25% | −2.83% to −2.14% |
| GF16 8+4, 1 KiB | −2.01% | −2.33% |
| GF16 8+4, 4 KiB | −2.40% to −0.44% | −8.19% to −1.19% |
| GF16 16+4, 256 KiB | −52.92% to −50.52% | +0.03% to +2.00% |

The 64-byte case had one qualifying Linux comparison and three
qualifying macOS comparisons. An independent Linux retest of
16+4 at 256 KiB reproduced the elapsed and process CPU reductions.
Across 64 warmed calls on each host, GF16 8+1 at 64 B went
from two allocation requests and 88 requested bytes per call to
zero. GF8 8+2 at 1 KiB went from three requests to one.
GF16 16+4 at 256 KiB went from five requests to one, with
requested bytes falling from 1,048,672 to 1,048,576.

## Use stack scratch for small Leopard multi-parity verification

The whole-shard verifier uses a 1 KiB stack buffer for multiple
parity shards whose combined length is at most 1 KiB. It borrows
one slice per parity shard and uses the same serial encoder for
regeneration. The eight inline shard views are separate from
the parity data buffer.

The native release probes compared against `0a22b169` with SIMD
enabled. The two builds ran in the same process against the same
fixture and each rejected a flipped parity byte before timing.
Linux x86_64 used Rust 1.100.0 and was pinned to one logical CPU.
macOS ARM64 used Rust 1.100.1. Each sample used the median of five
35 ms measurement windows. ABBA and BAAB comparisons required
at most 5% same-side drift in elapsed and process CPU time.

| Valid parity verification | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: |
| GF16 8+4, 256 B | −4.97% to −3.84% | −4.68% to +1.06% |
| GF8 8+2, 512 B | +1.11% to +3.43% | −1.09% to +6.91% |
| GF8 8+2, 576 B | −1.15% to +4.36% | −6.89% to +6.90% |
| GF16 8+1, 64 B | −3.57% to −0.23% | −0.89% |
| GF16 16+4, 256 KiB | −1.48% to +0.87% | −2.02% to +0.29% (retest) |

Across 64 warmed verifications per case on each platform, GF16
8+4 at 256 B and GF8 8+2 at 512 B each went from one allocation
request of 1,024 bytes per operation to zero. The 576-byte GF8
control requests 1,152 bytes of parity storage, above the stack
buffer limit.

The initial macOS A/A baseline exceeded the drift limit for
GF16 16+4 at 256 KiB. All baseline groups and six paired
comparisons qualified in the macOS retest reported in the table.
The macOS retest of the GF8 576-byte control measured
+2.39% to +3.84% elapsed.

## Reuse validated workspace buffers

`verify_with_workspace` checks the supplied shards before
preparing parity storage and dispatches directly to the
verifier. `verify_with_workspace_par` uses the same shortcut
for Classic single-parity XOR verification. The public
caller-buffer methods check the supplied scratch shape before
regenerating parity.

Native release probes compared against `7f53438d` with SIMD
enabled, one codec job, and warm verification workspaces. Each
probe validated the fixture and rejected a flipped parity byte
before timing. Linux x86_64 used Rust 1.100.0 with affinity to one
logical CPU. macOS ARM64 used Rust 1.100.1. The Linux table uses
independently built binaries and five 75 ms windows per sample.
The macOS table uses both builds in one process and five 35 ms
windows per sample. Samples use the window median, with a 5%
drift limit for A/A and same-side ABBA or BAAB comparisons.

| Classic, 64 B per shard | Linux elapsed change | macOS process CPU change |
| --- | ---: | ---: |
| 8+1, `verify_with_workspace` | −5.81% to −5.64% | −17.53% to −9.57% |
| 8+1, `verify_with_workspace_par` | −2.97% to −2.58% | −12.14% to −5.34% |

macOS elapsed-time drift exceeded the limit during the final
run. The CPU-time comparisons above passed their own drift
checks. The independent Linux probe measured smaller changes
than the same-process Linux probe, including on the
caller-buffer control. The table uses the independent Linux
results.

The Linux Classic 16+4 parallel workspace control changed by
+1.19% to +1.62% elapsed. Independent Linux A/A drift exceeded
5% in the short Leopard GF8 and GF16 controls. Across 64
warmed calls on each host, the paired probe recorded zero
allocation requests for both versions in the reported layouts.

## Check prepared workspace shape in constant time

`VerifyWorkspace` records whether every parity buffer completed
the most recent resize. The release-build reuse path checks the
parity count and first buffer length. If resizing was
interrupted, the next verification prepares every buffer again
before writing parity.

Native release probes compared against `23cf12d5` with SIMD
enabled, one codec job, and a warm workspace. Independently
built binaries verified the same encoded fixture and checked
rejection of a flipped parity byte before timing. Linux x86_64
used Rust 1.100.0 and was pinned to one logical CPU. macOS ARM64
used Rust 1.100.1. Samples use the median of five 75 ms windows.
The A/A baseline and same-side ABBA or BAAB comparisons used a
5% drift limit. Mac elapsed-time drift exceeded that limit, so
the Mac column uses qualifying process CPU measurements.

| Layout and verification | Linux elapsed change | macOS process CPU change |
| --- | ---: | ---: |
| Classic 2+128, 1 B, serial | −8.03% to −7.93% | −2.99% |
| Classic 4+64, 64 B, parallel API | −3.52% to −2.83% | −3.13% to −1.86% |
| Classic 2+32, 64 B, serial | −2.65% to +3.87% | −2.08% to −0.74% |
| Classic 8+1, 64 B, parallel API | −2.21% to −1.01% | +1.44% to +2.31% |
| Leopard GF8 8+16, 64 B, parallel API | −1.15% to +1.13% | +2.04% |
| Leopard GF16 8+32, 64 B, serial | −0.97% to +0.87% | A/A CPU drift exceeded 5% |

The qualifying macOS Classic 2+128 and Leopard GF8 8+16
comparisons each came from one order.

## Compare Classic parity copies directly

When a Classic layout has one data shard and every effective
parity coefficient is one, `verify` and `verify_par` compare
the data with each parity shard after validating counts and
lengths. Mixed or non-identity coefficients use the matrix
encoder. The caller-buffer and workspace APIs regenerate
parity into their supplied scratch before comparison.

Native release probes compared against `96f66d21` with SIMD
enabled and one codec job. Independently built binaries used
the same generated bytes, verified valid parity, and checked
rejection of a flipped parity byte. Linux x86_64 used Rust
1.100.0 and affinity to one logical CPU. macOS ARM64 used Rust
1.100.1. Samples use the median of five 75 ms windows. A/A and
same-side ABBA or BAAB comparisons use a 5% drift limit.
The macOS wall-clock baseline drifted, so the table reports
qualifying process CPU measurements on that platform.

| Verification workload | Linux elapsed change | macOS process CPU change |
| --- | ---: | ---: |
| Classic 1+1, 4 MiB, valid, serial | −56.36% to −55.98% | −50.18% to −50.15% |
| Classic 1+1, 4 MiB, valid, parallel API | −56.28% to −56.26% | −51.59% to −50.99% |
| Classic 1+3, 1 MiB, identity parity, serial | −57.05% to −56.74% | −49.74% to −48.36% |
| Classic 1+1, 4 MiB, first parity byte corrupted | −99.99% | −99.99% |
| Classic 1+3, 1 MiB, Cauchy control | +0.04% | −1.66% to +0.58% |
| Leopard GF16 16+4, 256 KiB, parallel API | −0.71% to +0.03% | +0.36% to +1.79% |

Over 64 warmed calls per workload on each platform, Classic 1+1
at 4 MiB went from one allocation request of 4 MiB per call to
zero. Classic 1+3 at 1 MiB went from one 3 MiB allocation request
per call to zero. The Cauchy control retained its 3 MiB
allocation request.

The Classic 8+1, 64-byte control exceeded the drift limit in
the initial comparisons and the repeat run. The table uses
the cases that passed the paired drift checks.

## Copy small Classic parity shards directly

The Classic 1+1 serial matrix encoder copies the data shard
when the effective parity coefficient is one and the shard
has at most 16,384 elements. The fast path covers one serial
coding chunk. Larger shards use the cache-blocked encoder.

Native release probes compared against `5a30a5b9` with SIMD
enabled and one codec job. Independently built binaries encoded
the same input and checked the output against scalar matrix
arithmetic before and after timing. Linux x86_64 used Rust
1.100.0 and affinity to one logical CPU. macOS ARM64 used Rust
1.100.1. Each sample uses the median of five 75 ms windows.
A/A and same-side ABBA or BAAB comparisons use a 5% drift limit.

| Classic encoding workload | Linux elapsed change | macOS process CPU change |
| --- | ---: | ---: |
| 1+1, 256 B, serial | −52.17% | −41.60% |
| 1+1, 16 KiB, serial | −3.95% | −3.92% to −2.79% |
| 1+1, 4 MiB, serial | −2.29% to +3.73% | A/A CPU drift exceeded 5% |
| Cauchy 1+3, 256 B, serial control | +5.10% to +8.65% | +3.41% |
| 8+1, 64 B, parallel API control | −2.85% to −1.03% | −1.55% to +0.72% |

The macOS 256-byte wall-clock comparisons exceeded the drift
limit. Its qualifying CPU comparison showed the reduction
above. The macOS 16 KiB elapsed time fell by 2.57%–3.07%.
The qualifying Linux 256-byte and 16 KiB comparisons each
came from one order. An earlier full-shard-copy trial at 4 MiB
increased Linux elapsed time by 15.57%. The final chunk limit
uses the cache-blocked matrix path at that size.

Both versions made zero heap allocation requests across 64
warmed calls in the reported layouts. The Linux Cauchy
control starts at roughly 18–19 ns per call, so the measured
increase corresponds to roughly 1–2 ns.

## Block large Classic single-parity XOR

On x86_64 and AArch64, Classic `fast_one_parity` uses the
blocked XOR kernel for 4–16 data shards of at least 256 KiB
when the field exposes complete GF8 byte views. The encoder
checks all views before writing parity. Unavailable or
inconsistent views use the generic field addition path.

Native release probes compared against `0b22c975` with SIMD
enabled. Independently built binaries encoded identical input
and checked every output against a scalar matrix reference
before and after timing. The parallel API cases used one
codec job. Linux x86_64 used Rust 1.100.0 with affinity to one
logical CPU. macOS ARM64 used Rust 1.100.1. Each sample uses
the median of five 75 ms windows. A/A and same-side ABBA or
BAAB comparisons use a 5% drift limit.

| Classic encoding workload | Linux elapsed change | macOS elapsed change |
| --- | ---: | ---: |
| 4+1, 1 MiB, serial | −41.35% | A/A elapsed drift exceeded 5% |
| 8+1, 1 MiB, serial | −54.04% to −53.60% | −37.98% to −35.46% |
| 16+1, 4 MiB, parallel API | −29.84% to −29.46% | A/A elapsed drift exceeded 5% |
| 8+1, 256 KiB, serial | −39.51% to −38.87% | −46.99% |
| 8+1, 64 KiB, serial control | −0.16% to +1.24% | −3.95% to +0.65% (retest) |
| 8+1, 64 B, parallel API control | −0.91% to +1.01% | +2.69% |
| 16+4, 256 KiB, parallel API control | +3.61% | −2.20% to −0.66% |

The macOS retest of 4+1 at 1 MiB showed a 46.61% process CPU
time reduction in the order that passed the CPU drift checks.
Each platform recorded zero heap allocations per call over
64 warmed encodes in the reported workloads.

## Parallelize large Classic single-parity XOR

Classic `encode_sep_par` and `encode_par` can split one parity
output between two Rayon tasks. The path requires the existing
blocked XOR layout and byte views, a shard of at least 4 MiB,
and permission for two jobs from both the codec's parallel
policy and the active pool. Each task runs the blocked kernel
over a disjoint output range. The encoder rounds the split
up to 64 KiB and the final range handles the tail.

Native release probes compared against `d43d8005` with SIMD
enabled. Linux used independently built binaries and macOS
repeated the 4 MiB cases with both builds in the same process.
Each probe checked parity against a scalar reference. The
parallel workloads ran in a four-worker Rayon pool. Linux
x86_64 used Rust 1.100.0 with affinity to eight logical CPUs.
macOS ARM64 used Rust 1.100.1. Each sample uses the median of
five 75 ms windows. The A/A baseline and same-side ABBA or BAAB
comparisons use a 5% drift limit.

| Classic parallel encoding, 4 MiB per shard | Linux elapsed change | Linux process CPU change | macOS elapsed change | macOS process CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1 | −43.11% to −42.66% | +23.19% to +24.18% | A/A drift exceeded 5% | A/A drift exceeded 5% |
| 16+1 | −35.78% to −35.34% | +30.82% to +31.41% | −44.32% to −32.35% | +10.65% to +36.11% |

In the Linux threshold controls, the 8+1 elapsed change was
−0.66% to +0.03% at 1 MiB and −1.11% to −0.56% at 2 MiB.
The Linux 8+1 one-worker control at 4 MiB ranged from −3.50%
to +4.43% elapsed. At 64 B, the Linux 8+1 control increased by
2.43%–2.48% elapsed.

## Parallelize large Classic single-parity verification

Classic `verify_par`, `verify_with_buffer_par`, and
`verify_with_workspace_par` share the two-task encoder for
eligible `fast_one_parity` shards of at least 4 MiB. The
verifier regenerates the complete parity shard before it
compares with the supplied parity, including when the input
parity is corrupt.

Native release probes compared against `0f12be0a` with SIMD
enabled. Independently built binaries verified identical valid
input and checked a flipped parity byte before timing. The
parallel workloads ran in a four-worker Rayon pool unless
listed as a one-worker control. Linux x86_64 used Rust
1.100.0 with affinity to eight logical CPUs. macOS ARM64 used
Rust 1.100.1. Samples use the median of five 75 ms windows.
A/A and same-side ABBA or BAAB comparisons use a 5% drift limit.

| Classic verification, 4 MiB per shard | Linux elapsed change | Linux process CPU change | macOS elapsed change | macOS process CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1, caller buffer | −32.60% to −29.50% | +28.51% to +33.93% | −29.81% | +27.77% |
| 16+1, reusable workspace | −31.10% to −29.26% | +32.36% to +34.67% | −46.45% | −0.38% |

The macOS caller-buffer result comes from a qualifying retest
that alternated both builds in one process on the same input
and output buffers. Each macOS result had one qualifying order.
The independent `verify_par` results for Classic 8+1 at 4 MiB
exceeded the drift limit on both platforms.

In 64 warmed calls per case, both builds made zero heap
allocation requests through the caller-buffer and reusable
workspace APIs. In the measured Classic 8+1, 4 MiB
`verify_par` workload, each call allocated one 4 MiB parity
buffer.

## Verify large Classic XOR parity in tiles

For ordinary `verify_par`, eligible Classic byte shards use
the existing two-job policy at 4 MiB and above. After checking
all input and parity byte views, the verifier compares the
first 16 KiB before scheduling the other ranges. The two jobs
compare regenerated parity in 64 KiB tiles using stack
scratch. A serial decision or an unavailable byte view uses
full-shard regeneration.

Native release probes compared against `c2661bf0` with SIMD
enabled. Both builds verified the same valid or deliberately
corrupted shards in a four-worker Rayon pool unless marked as
a one-worker control. Linux x86_64 used Rust 1.100.0 with
affinity to eight logical CPUs. macOS ARM64 used Rust 1.100.1.
A/A and same-side ABBA or BAAB comparisons use a 5% drift
limit. Targeted paired retests alternated both builds in the
same process to compare the same input buffers.

| Classic `verify_par`, 4 MiB per shard | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1, valid | −30.06% to −22.99% | −18.88% to −12.45% | A/A elapsed drift exceeded 5% | −16.52% to −13.89% |
| 16+1, valid | −17.01% to −14.39% | −10.86% to −9.29% | A/A elapsed drift exceeded 5% | −14.66% |
| 8+1, first parity byte corrupt | −99.61% to −99.59% | −99.82% to −99.81% | −99.54% to −99.53% | −99.77% to −99.76% |
| 8+1, last parity byte corrupt | −34.73% to −25.97% | −25.41% to −16.20% | A/A elapsed drift exceeded 5% | −14.25% |

The Linux valid-shard results use independently built binaries.
The macOS table and the Linux corruption rows use paired
retakes. CPU-only results require passing both the CPU A/A
and same-side CPU drift checks. The macOS 16+1 valid result
and last-byte corruption result each had one qualifying
CPU comparison.

In 64 warmed calls of each listed parallel workload on each
platform, the baseline requested one 4 MiB heap buffer per
operation. The tiled verifier made zero heap allocation
requests in the same workloads. The 4 MiB one-worker control
requested 4 MiB per operation in both builds.

## Stop Classic XOR verification after a mismatch

The two Classic `verify_par` jobs share a per-call mismatch flag.
Each task checks the flag before regenerating its next 64 KiB tile,
so a mismatch can stop work in the other range. The first 16 KiB
is checked before scheduling either job. The buffer and workspace
APIs still regenerate full parity for their callers.

The paired release probe alternated baseline `46a6ff2f` and the
candidate in one process with SIMD enabled. It checked the expected
result for each call and used the same 4 MiB shards in a four-worker
Rayon pool. For the corruption cases, the parity byte at 16 KiB,
2 MiB + 16 KiB, or the end of the shard was flipped. Linux x86_64
used Rust 1.100.0 with affinity to eight logical CPUs.
macOS ARM64 used Rust 1.100.1. Samples use the median of five 50 ms
windows, or five 125 ms windows in the macOS retest. A/A baseline
and same-side ABBA or BAAB drift must stay within 5%.

| Classic `verify_par`, 4 MiB per shard | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1, first tile of first job corrupt | −95.50% to −95.32% | −87.99% to −87.59% | −94.55% to −94.46% | −85.18% to −84.91% |
| 8+1, first tile of second job corrupt | −95.07% to −94.90% | −87.17% to −86.77% | −92.94% to −92.81% | −83.98% to −82.95% |
| 8+1, valid | −0.49% to +0.05% | −0.44% to +0.05% | A/A drift exceeded 5% | A/A drift exceeded 5% |
| 16+1, valid | −0.57% to +0.47% | −0.36% to +0.25% | −7.97% to +2.27% | −7.65% to +2.26% |
| 8+1, last byte corrupt | −3.44% to −2.64% | −2.77% to −2.19% | −1.83% | −0.58% |

The table includes only comparisons that passed both drift checks.
On macOS the first-job corruption case qualified in all six original
comparisons. The retest qualified in three comparisons for second-job
corruption and five for 16+1 valid shards. The tail row uses the single
qualifying original macOS comparison. Repeat benchmarks for the 8+1
valid and tail cases had no qualifying macOS A/A baseline.

## Use blocked XOR for Classic single-parity recovery

With Classic `fast_one_parity`, one missing data or parity shard
can be recovered by XORing all surviving shards. Serial reconstruction
reuses the encoder's blocked XOR kernel on x86_64 and AArch64 for
4–16 data shards of at least 256 KiB with valid GF8 byte views.
The reconstruction plan still validates the layout and the destination
before executing.

The paired release probes compared against `fc67283f` with SIMD enabled.
Each build used a prepared `ReconstructWorkspace` and a reusable
`ShardSlot` destination. Both builds restored the exact original shard
before timing. Linux x86_64 used Rust 1.100.0 with one logical CPU pinned.
macOS ARM64 used Rust 1.100.1. Each sample is the median of five 65 ms
windows. The macOS 256 KiB and parity cases used five 110 ms windows in
the retest. The A/A and same-side ABBA or BAAB drift limit was 5%.

| Classic serial recovery | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1, data, 1 MiB + 13 bytes | −52.54% to −52.28% | −52.54% to −52.28% | −37.90% to −36.09% | −37.90% to −36.08% |
| 16+1, data, 1 MiB + 13 bytes | −54.02% to −53.76% | −54.02% to −53.76% | −38.83% | −38.83% |
| 8+1, parity, 1 MiB + 13 bytes | −52.53% to −52.29% | −52.54% to −52.29% | −39.03% to −36.47% | −38.98% to −36.52% |
| 8+1, data, 256 KiB | −38.48% to −38.42% | −38.48% to −38.42% | −39.19% to −36.82% | −39.16% to −37.01% |
| 8+1, data, 64 KiB control | +0.03% to +0.12% | +0.04% to +0.11% | −0.95% to +2.52% | −0.95% to +2.55% |
| 8+1, data, ordinary matrix control, 1 MiB + 13 bytes | 0.00% to +0.27% | −0.01% to +0.27% | −3.64% to +2.27% | −3.09% to +2.52% |

The macOS 16+1 result represents one qualifying comparison. The parity
retest qualified in three of six comparisons, and the 256 KiB retest
qualified in all six. The Linux cases qualified in all six comparisons.

## Parallelize blocked XOR for Classic single-parity recovery

Parallel reconstruction uses the shared blocked XOR kernel for eligible
Classic `fast_one_parity` shards of at least 4 MiB. The codec validates
GF8 byte views, then partitions the missing destination into disjoint
ranges aligned to 64 KiB. The existing reconstruction policy and the
active pool's capacity bound the number of tasks.

Native paired release probes compared with `f976b9e8`, with SIMD enabled.
Both builds used `reconstruct_with_workspace_par` and reusable
`ShardSlot` destinations and verified the original bytes before timing.
Linux x86_64 used Rust 1.100.0 and affinity to eight logical CPUs.
macOS ARM64 used Rust 1.100.1. Samples use the median of five 85 ms
windows. The A/A and same-side ABBA or BAAB drift limit was 5%.
The codec and pool both used a four-job budget unless stated otherwise.

| Classic parallel recovery, 4 MiB + 13 bytes per shard | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1, data | −53.46% to −52.90% | −50.19% to −49.75% | −13.36% to −9.22% | −13.73% to −10.22% |
| 16+1, data | −19.84% to −18.22% | −19.31% to −17.73% | −26.24% to −19.53% | −28.88% to −22.67% |
| 8+1, parity | −52.32% to −51.16% | −49.09% to −48.09% | −15.70% to −15.29% | −15.47% to −14.51% |
| 8+1, data, two-job budget | −58.36% to −57.27% | −56.98% to −55.49% | −30.64% to −24.95% | −31.54% to −26.05% |
| 8+1, data, eight-job budget | −11.64% to −10.91% | −15.66% to −15.02% | −15.68% to −12.88% | −19.45% to −16.99% |
| 16+1, data, eight-job budget | −1.20% to +1.49% | −8.03% to −5.55% | −20.93% to −15.00% | −23.95% to −16.19% |

On macOS each case had at least one qualifying A/A group, and two to
six candidate comparisons passed both elapsed and CPU drift checks.
On Linux each case had at least three qualifying A/A groups, and four
to six candidate comparisons passed both checks.

## Reuse the parity row in Classic single-parity plans

A valid Classic `fast_one_parity` layout can have only one missing
shard. For characteristic-two fields, the coefficients for recovering
missing data are the same all-ones row already stored in the encoding
matrix. Scoped recovery, workspaces, and streams borrow that row after
validating the layout. This path skips inverse construction, lookup,
and insertion even when the inverse cache is enabled.

Native paired release probes compared against `d815c05b` with SIMD
enabled. Each build called serial `reconstruct` on a reusable `ShardSlot`
destination and checked the result byte for byte before timing. Warm
cases reused the same erasure pattern with the baseline cache enabled.
Uncached cases disabled the cache on both builds. Linux x86_64 used
Rust 1.100.0 with affinity to one logical CPU, and macOS ARM64 used
Rust 1.100.1. Each sample is the median of five 65 ms windows. The A/A
baseline and same-side ABBA or BAAB drift limit was 5%.

| Classic serial recovery | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1 data, 128 B, warm | −28.01% to −27.48% | −28.01% to −27.50% | −12.65% to −10.39% | −12.64% to −10.08% |
| 8+1 data, 128 B, uncached | −39.79% to −39.41% | −39.79% to −39.41% | −44.98% to −43.91% | −44.96% to −43.91% |
| 32+1 data, 128 B, uncached | −29.93% to −29.02% | −29.93% to −29.02% | −31.15% to −28.62% | −31.14% to −28.69% |
| 8+1 data, 4 KiB, warm | −7.04% to −6.41% | −7.03% to −6.40% | −3.09% to +1.50% | −3.01% to +1.27% |
| 8+1 parity, 128 B, warm control | −0.40% to −0.18% | −0.41% to −0.18% | −7.86% to −4.40% | −7.63% to −4.37% |
| 8+1 ordinary matrix data, 128 B, warm control | +0.45% to +0.65% | +0.46% to +0.65% | +1.98% to +2.15% | +1.40% to +1.92% |

On Linux all six comparisons per case passed both checks. On macOS
each case had at least two qualifying A/A groups and two to six
qualifying candidate comparisons. The ordinary matrix control retains
its inverse-based plan and records a small slowdown in this probe.

## Use direct XOR for small Classic single-parity recovery

Serial Classic GF8 `fast_one_parity` recovery of 64–256 B shards
uses the encoder's field-addition loop for layouts with 4–16 data
shards. Each call writes the missing data or parity shard from the
validated survivors. The loop uses field elements directly, so it
also works when the field provides no GF8 byte views.

Native paired release probes compared against `487cf01e` with SIMD
enabled. Each build used serial `reconstruct` and a reusable
`ShardSlot` destination and checked the recovered bytes before timing.
Linux x86_64 used Rust 1.100.0 with affinity to one logical CPU.
macOS ARM64 used Rust 1.100.1. Each sample is the median of five
65 ms windows. The A/A and same-side ABBA or BAAB drift limit was 5%.

| Classic serial data recovery | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1, 64 B | −5.05% to −3.01% | −5.05% to −3.01% | −8.70% to −6.54% | −8.61% to −6.68% |
| 16+1, 128 B | −18.01% to −16.57% | −18.00% to −16.57% | −11.27% to −7.13% | −10.83% to −6.99% |
| 8+1, 129 B | −7.21% to −5.03% | −7.20% to −5.03% | −8.79% to −4.17% | −7.77% to −5.68% |
| 16+1, 256 B | −12.71% to −11.34% | −12.71% to −11.33% | −5.24% to −1.15% | −5.18% to −1.28% |
| 8+1, 512 B control | −0.67% to +3.85% | −0.68% to +3.85% | −1.33% to +1.65% | −1.35% to +1.51% |

All six Linux comparisons per case passed both drift checks. The macOS
cases each had at least one qualifying A/A group and three to six
qualifying candidate comparisons.

## Borrow the single Classic recovery destination directly

In the generic serial Classic `fast_one_parity` executor, one missing shard
defines the destination and the two survivor ranges. The executor
borrows these slices directly and checks every survivor view before
initializing the destination. Both `reconstruct` and
`reconstruct_with_workspace` use this executor.

Native paired release probes compared against `95de9b40` with SIMD
enabled. Each build restored a reusable `ShardSlot` and checked the
recovered bytes before timing. Linux x86_64 used Rust 1.100.0 with
affinity to one logical CPU. macOS ARM64 used Rust 1.100.1. Each
sample is the median of five 65 ms windows. The A/A and same-side
ABBA or BAAB drift limit was 5%.

| Classic serial recovery | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1, data, 64 B | −24.93% to −21.88% | −24.93% to −21.88% | −28.03% to −22.38% | −26.63% to −22.78% |
| 16+1, data, 128 B | −25.23% to −23.85% | −25.23% to −23.85% | −25.73% to −14.46% | −25.46% to −15.49% |
| 32+1, data, 128 B | −18.10% to −14.58% | −18.10% to −14.59% | −8.92% to −8.44% | −8.28% to −7.65% |
| 8+1, parity, 128 B | −23.66% to −22.96% | −23.66% to −22.96% | −25.94% to −21.87% | −26.09% to −22.65% |
| 8+1, data, 128 B, prepared workspace | −42.04% to −40.67% | −42.05% to −40.67% | −31.31% to −27.35% | −31.47% to −27.56% |
| 8+1, ordinary matrix data control, 128 B | −0.41% to +2.19% | −0.40% to +2.19% | −1.80% to +2.53% | −1.21% to +2.27% |

Linux had at least three qualifying A/A groups per case and four to
six qualifying candidate comparisons. macOS had at least two such
A/A groups and two to six qualifying candidate comparisons per case.

## Recover a single Classic erasure directly after validation

The generic serial Classic `fast_one_parity` entry points reuse the
present-prefix scan and validate all remaining shard lengths. A
recoverable layout has exactly one erasure. For characteristic-two
fields and a requested missing shard, the executor uses the all-ones
parity row and the two survivor ranges directly. This skips the scoped
plan and its index lists.

Native paired release probes compared against `8e7411ee` with SIMD
enabled. Each build worked on a reusable `ShardSlot` and checked the
recovered bytes before timing. Linux x86_64 used Rust 1.100.0 with
affinity to one logical CPU. macOS ARM64 used Rust 1.100.1. Each sample
is the median of five 65 ms windows. The A/A and same-side ABBA or
BAAB drift limit was 5%.

| Classic serial recovery | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1, data, 64 B | −23.31% to −21.27% | −23.31% to −21.27% | −25.08% to −22.22% | −25.11% to −22.22% |
| 16+1, data, 128 B | −7.37% to −6.26% | −7.37% to −6.26% | −20.84% to −17.05% | −20.75% to −17.05% |
| 8+1, parity, 128 B | −27.54% to −25.00% | −27.54% to −25.01% | −20.21% to −19.78% | −20.14% to −19.72% |
| 8+1, all shards present, 128 B | +1.96% to +3.84% | +1.96% to +3.83% | −2.15% to +2.84% | −2.13% to +3.50% |
| 8+1, prepared workspace control, 128 B | +0.40% to +0.90% | +0.40% to +0.88% | −4.03% to −1.93% | −4.07% to −1.86% |
| 8+1, ordinary matrix control, 128 B | +0.08% to +2.37% | +0.08% to +2.38% | −0.70% to +0.63% | −0.69% to +0.61% |

The Linux cases had at least three qualifying A/A groups and five to
six qualifying candidate comparisons. The macOS cases had at least one
qualifying A/A group and four to six qualifying candidate comparisons.

## Compare present shard lengths against one validated length

Classic reconstruction validates the first present shard and uses
its nonzero length for the rest of the prefix. The scanner stops at
the first erasure. A zero-length or mismatched shard still reports
its error in shard order, before any output is initialized.

Native paired release probes compared against `2e297dce` with SIMD
enabled. Each build used the serial reconstruction API and reusable
`ShardSlot` buffers. Missing-shard cases checked the restored bytes
before timing. Linux x86_64 used Rust 1.100.0 and was pinned to one
logical CPU. macOS ARM64 used Rust 1.100.1. Each sample is the median
of five 65 ms windows. The A/A and same-side ABBA or BAAB drift limit
was 5%.

| Classic serial reconstruction | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1, all shards present, 128 B | −21.24% to −19.51% | −21.25% to −19.51% | −7.75% to −3.52% | −7.67% to −4.70% |
| 16+1, all shards present, 128 B | −20.37% to −18.02% | −20.37% to −18.02% | −8.29% to −5.59% | −8.29% to −5.38% |
| 32+1, all shards present, 128 B | −20.25% to −18.45% | −20.24% to −18.46% | −14.51% to −9.19% | −14.66% to −8.71% |
| 8+1, missing data, 64 B | −2.26% to −0.85% | −2.26% to −0.86% | −4.35% to +1.80% | −3.64% to +1.78% |
| 8+1, ordinary matrix recovery control, 128 B | +0.87% to +2.29% | +0.87% to +2.29% | −1.43% to −0.50% | −1.43% to −0.49% |
| 8+1, prepared workspace recovery control, 128 B | +0.39% to +1.69% | +0.38% to +1.69% | −1.61% to −0.02% | −1.59% to −0.10% |

The Linux cases had at least three qualifying A/A groups and five to
six qualifying candidate comparisons. The macOS cases had at least two
qualifying A/A groups and three to five qualifying candidate comparisons.

## Match prepared Classic workspace layouts directly

The common reuse path checks each shard against the prepared length
or erasure. A mismatch resumes validation from that shard, using any
length established by the matching prefix. Malformed shard lengths
still take precedence over a changed erasure pattern, and no shard
length is read twice.

Native paired release probes used SIMD and compared against the
[baseline commit](https://github.com/houseme/rustfs-erasure-codec/commit/c7ba8404b3d71fb26d974d268fdb9516765b4fa5). Each build used reusable `ShardSlot` destinations and
checked the restored bytes before timing. Linux x86_64 used Rust
1.100.0 and pinned timing to one logical CPU. macOS ARM64 used Rust
1.100.1. Each sample is the median of five 65 ms windows. The A/A and
same-side ABBA or BAAB drift limit was 5%.

| Classic serial reconstruction | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1, reuse, 128 B, middle data shard missing | −3.30% to −2.18% | −3.29% to −2.19% | −2.78% to −2.17% | −2.53% to −2.13% |
| 16+1, reuse, 128 B, middle data shard missing | −8.93% to −8.35% | −8.93% to −8.34% | −3.78% to +1.99% | −3.99% to +1.86% |
| 32+1, reuse, 128 B, middle data shard missing | −9.31% to −6.58% | −9.31% to −6.58% | −4.32% to +0.77% | −4.96% to −0.39% |
| 8+1, reuse, 128 B, all shards present | −36.07% to −34.91% | −36.07% to −34.91% | −25.38% to −24.08% | −25.38% to −24.13% |
| 8+1, reuse, 128 B, first data shard missing | −8.20% to −5.34% | −7.34% to −5.34% | −1.98% to +2.48% | −2.97% to +1.74% |
| 8+1, no workspace, 64 B, missing-data control | +0.75% to +3.75% | +0.75% to +3.75% | −1.05% to +3.27% | −1.07% to +3.29% |

The Linux cases had three to four qualifying A/A groups and five to
six qualifying candidate comparisons. The macOS cases had one to four
qualifying A/A groups and two to six qualifying candidate comparisons.

## Compare workspace format coefficients contiguously

Equivalent codecs can reuse the same Classic reconstruction workspace.
When their encoding matrices are independently allocated, format equality
checks the matrix dimensions and compares the row-major coefficients as
one slice. Shared matrices still use pointer identity. The workspace
reports dimension-specific errors before checking coefficients.

Native paired release probes compared against `9b7d710c` with SIMD enabled.
Each build used reusable `ShardSlot` buffers and verified the recovered
bytes before timing. For independently built codecs, a separate codec with
the same settings prepared the workspace. Linux x86_64 used Rust 1.100.0
with one logical CPU pinned. macOS ARM64 used Rust 1.100.1. Samples are the
median of five 65 ms windows. A/A and same-side ABBA or BAAB drift must
remain within 5%.

| Classic serial reconstruction | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 32+1, independent equivalent codec, all present, 128 B | −62.74% to −59.87% | −62.74% to −59.87% | −49.63% to −43.84% | −49.64% to −43.88% |
| 8+1, independent equivalent codec, data missing, 128 B | −6.32% to −4.40% | −6.31% to −4.40% | −22.88% to −19.04% | −22.85% to −19.00% |
| 128+1, independent equivalent codec, data missing, 128 B | −12.96% to −11.04% | −12.96% to −11.04% | −9.41% to −7.66% | −9.51% to −8.06% |
| 8+1, shared format, data missing, 128 B | +0.45% to +2.89% | +0.45% to +2.89% | −0.84% to +1.47% | −0.85% to +0.76% |
| 32+1, shared format, data missing, 128 B | −6.28% to −4.84% | −6.28% to −4.84% | +1.78% to +7.08% | +2.03% to +8.06% |
| 8+1, no workspace, data missing, 64 B | −2.50% to −1.60% | −2.50% to −1.60% | −2.04% to +1.04% | −2.14% to +0.97% |

Linux had two to four qualifying A/A groups per case, and all six
candidate comparisons qualified for each case. On macOS, two to four
A/A groups and three to six candidate comparisons qualified per case.

## Reuse serial kernels in parallel Classic workspace fallbacks

When the Classic reconstruction policy selects serial execution, the
generic and `Option<Vec<u8>>` parallel workspace entry points share the
existing serial kernel dispatch. With `fast_one_parity`, eligible short
shards use direct field addition and eligible large byte shards use
blocked XOR. A policy decision to use parallel execution continues
through the parallel dispatcher.

Native paired release probes compared against `415da76b` with SIMD
enabled. Both builds recovered into reusable `ShardSlot` buffers and
checked the bytes before timing. The same four-thread pool was used in
both builds. The two large serial cases set `max_parallel_jobs(1)`.
Linux x86_64 used Rust 1.100.0 with affinity to four logical CPUs.
macOS ARM64 used Rust 1.100.1. Each sample is the median of five
65 ms windows. The A/A and same-side ABBA or BAAB drift limit was 5%.

| Classic workspace recovery through the parallel API | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1, 64 B, serial decision | −9.41% to −5.89% | −9.42% to −5.89% | −9.72% to −7.58% | −9.76% to −7.59% |
| 16+1, 128 B, serial decision | −21.41% to −19.11% | −21.41% to −19.11% | −8.43% to −5.31% | −7.11% to −5.08% |
| 8+1, 1 MiB, one-job limit | −53.19% to −51.87% | −53.19% to −51.87% | −34.62% to −30.52% | −34.46% to −30.50% |
| 16+1, 4 MiB, one-job limit | −55.50% to −54.81% | −55.48% to −54.80% | −25.04% to −23.74% | −25.02% to −23.75% |
| 8+1, 4 MiB, parallel decision control | +0.64% to +1.75% | +0.80% to +1.57% | −9.97% to −6.04% | −8.41% to −4.89% |
| 8+1, 128 B, ordinary matrix control | +1.31% to +2.46% | +1.32% to +2.46% | −2.43% to +1.37% | −2.66% to +1.33% |

The macOS one-job results use paired retests with five 110 ms windows.
Each retest had four qualifying A/A groups and three qualifying
candidate comparisons. Linux had at least three qualifying A/A groups
and four to six qualifying candidate comparisons per case.

## Bind the single Classic Option destination directly

Serial Classic `fast_one_parity` recovery through the `Option<Vec<u8>>`
entry points borrows a single requested destination separately from
the two survivor ranges. This applies to the prepared serial workspace
API and to `reconstruct_opt` when its policy selects serial execution.

Native paired release probes compared against `a51d77ea` with SIMD
enabled. Each timed Option recovery cleared the missing slot before
the call, so its destination allocation is included. The generic
control used a reusable `ShardSlot`. Both builds checked the restored
bytes before timing. Linux x86_64 used Rust 1.100.0 with affinity to
four logical CPUs. macOS ARM64 used Rust 1.100.1. Both builds used a
four-thread Rayon pool. Each sample is the median of five 65 ms
windows, with a 5% A/A and same-side ABBA or BAAB drift limit.

| Classic GF8 recovery, 128 B per shard | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1, serial Option workspace | −11.60% to −10.70% | −11.60% to −10.69% | −24.12% to −20.96% | −24.11% to −21.08% |
| 8+1, `reconstruct_opt` with serial policy | −9.31% to −7.89% | −9.32% to −7.89% | −18.88% to −18.04% | −18.89% to −18.29% |
| 8+1, ordinary matrix serial Option workspace control | −1.41% to +2.07% | −1.41% to +2.07% | −3.64% to +1.26% | −3.29% to +1.13% |
| 8+1, generic serial workspace control | −1.58% to +0.44% | −1.58% to +0.43% | −2.00% to +1.58% | −1.87% to +2.14% |
| 16+1, parallel Option workspace entry control | −1.76% to +2.58% | −1.76% to +2.58% | −1.63% to +1.29% | −1.48% to +1.29% |

The Linux cases had three to four qualifying A/A groups and five to
six qualifying candidate comparisons. The macOS cases had two to
four qualifying A/A groups and four to six qualifying candidate
comparisons.

## Recover a serial Classic Option erasure without building a plan

When the first data shard is missing and its successor is present,
Classic `fast_one_parity` Option reconstruction can evaluate the
existing policy using that survivor's length. A serial decision uses
the generic single-erasure executor after layout validation. This
skips the temporary reconstruction plan and its shard-index lists.

Native paired release probes compared against `832806bb` with SIMD
enabled. Each Option recovery cleared the missing slot before the
timed call, so destination allocation is included. Both builds checked
the restored data before timing. Linux x86_64 used Rust 1.100.0 with
affinity to four logical CPUs. macOS ARM64 used Rust 1.100.1. Both builds
used a four-thread Rayon pool. Each sample is the median of five 65 ms
windows, with a 5% A/A and same-side ABBA or BAAB drift limit.

| Classic Option recovery | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1, 128 B, first data shard missing | −6.94% to −6.82% | −6.95% to −6.82% | −22.81% to −19.76% | −22.70% to −19.99% |
| 16+1, 128 B, first data shard missing | −6.26% to −4.59% | −6.25% to −4.58% | −29.34% to −28.68% | −29.33% to −28.69% |
| 8+1, 128 B, all shards present | −11.56% to −9.86% | −11.56% to −9.86% | +0.46% to +2.34% | +0.50% to +2.30% |
| 8+1, 128 B, ordinary matrix control | −0.10% to +2.55% | −0.10% to +2.55% | −0.51% to +0.81% | −0.38% to +0.81% |
| 8+1, 4 MiB, first data shard missing, parallel control | −0.43% to +1.69% | −1.04% to +0.61% | A/A drift exceeded 5% | −1.62% to +1.37% |

Linux had three to four qualifying A/A groups and three to four
qualifying comparisons per case. On macOS each 128 B case had four
qualifying A/A groups and three to four qualifying comparisons.
The macOS parallel control reports CPU time from a retest with five
110 ms windows. That retest met CPU drift checks but its elapsed
A/A groups exceeded the 5% limit.

## Recover a final Classic Option parity shard directly

After validating a serial Classic `fast_one_parity` reconstruction
plan for a missing parity shard of at most 256 bytes, `reconstruct_opt`
copies the first data shard into the destination allocation and XORs
the remaining data into it. This avoids zero-initializing the destination
and collecting another table of borrowed input slices.

Paired native release probes compared against `1a14d446` with SIMD
enabled. Each test cleared the missing slot and included destination
allocation. Both builds checked the restored bytes before timing.
Linux x86_64 used Rust 1.100.0 with affinity to four logical CPUs.
macOS ARM64 used Rust 1.100.1. Both builds used a four-thread Rayon
pool. Each sample is the median of five 65 ms windows. The A/A and
same-side ABBA or BAAB drift limit was 5%.

| Classic Option tail recovery and controls | Linux elapsed change | Linux CPU change | macOS elapsed change | macOS CPU change |
| --- | ---: | ---: | ---: | ---: |
| 8+1, 128 B, final parity shard missing | −48.62% to −43.46% | −48.62% to −43.46% | −24.19% to −21.23% | −23.98% to −21.25% |
| 16+1, 128 B, final parity shard missing | −40.12% to −36.91% | −40.12% to −36.91% | −26.16% to −21.26% | −26.08% to −21.25% |
| 8+1, 128 B, first data shard missing | +10.34% to +15.68% | +10.34% to +15.68% | −3.75% to −1.69% | −3.32% to −1.68% |
| 8+1, 128 B, all shards present | +5.69% to +8.25% | +5.69% to +8.26% | −0.06% to +2.11% | −0.05% to +2.09% |
| 8+1, 128 B, ordinary matrix, final parity control | +0.52% to +2.52% | +0.23% to +2.52% | −2.87% to −1.29% | −2.68% to −1.19% |

An independent Linux run built separate baseline and candidate
executables and pinned each to one logical CPU. At 8+1 and 128 B,
qualified paired timings showed 38.60%–41.92% lower elapsed time for
final parity recovery. The first-data-shard control ranged from a
0.96% decrease to a 2.25% increase in that run.

## Accelerate short Classic Option erasure recovery

With Classic GF8 `fast_one_parity` and serial policy, unprepared
`reconstruct_opt` and `reconstruct_data_opt` recover the first data
shard directly from the surviving Option slots when each shard is
at most 256 bytes. The full count and the survivor lengths are checked
before allocation. Both the leading-data and final-parity solvers
accumulate 64 B and 128 B shards in a fixed-width local array and copy
the result into the destination allocation once. AArch64 also uses a
fixed-width array for 256 B.

The release comparison used separately compiled binaries from
`b6b1a513` and the candidate, with independent Cargo target directories
and SIMD enabled. Linux x86_64 used Rust 1.100.0 and one pinned logical
CPU. macOS ARM64 used Rust 1.100.1. The probe checked recovered bytes
before timing and included clearing and allocating the missing shard
on each call. Each sample is the median of five 75 ms windows.
Each case required at least one stable A/A group. The table includes
only ABBA or BAAB groups within 5% same-side elapsed and CPU drift.

| Classic GF8 Option recovery | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| 8+1, 128 B, first data shard missing | −63.41% to −62.35% | −61.20% to −60.72% |
| 16+1, 128 B, first data shard missing | −65.10% to −64.14% | −67.15% to −65.21% |
| 8+1, 128 B, first data shard missing, data-only API | −62.98% to −62.11% | −61.22% to −60.21% |
| 8+1, 128 B, final parity shard missing | −27.40% to −24.07% | −28.64% to −25.67% |
| 8+1, 128 B, all shards present | −17.26% to −16.11% | −0.68% |
| 8+1, 128 B, middle data shard missing | +0.34% to +1.97% | −1.30% to +2.14% |
| 8+1, 128 B, ordinary matrix, first data shard missing | −2.12% to +3.10% | −1.03% to +3.11% |
| 8+1, 257 B, first data shard missing | +0.14% to +1.54% | −2.54% to +2.62% |

The macOS final-parity A/A gate passed on a dedicated rerun with the
same binaries. The macOS all-present result has one qualifying
comparison. The larger all-present difference on Linux is an
observation for these builds, with no attribution to the XOR kernel.

## Skip the plan for short Classic final parity recovery

When only the final parity shard is missing, Classic GF8
`reconstruct_opt` with `fast_one_parity` checks the shard count and all
survivor lengths for shards up to 256 B. If the policy selects serial
execution, it calls the existing short XOR kernel directly and publishes
the completed parity. Larger serial shards use the validated generic
single-parity recovery path, which also skips plan construction.
The generic validator preserves shard-count and length error precedence
for irregular layouts, and the scoped planner handles parallel recovery.

Release probes used separate Cargo projects and target directories for
the `6ed2d691` baseline and candidate with SIMD enabled. The probes
checked matching dependency lockfiles, distinct executable bytes, and
the presence of the new tail-recovery symbol only in the candidate.
Linux x86_64 used Rust 1.100.0 and one pinned logical CPU. macOS ARM64
used Rust 1.100.1. Each sample is the median of five 75 ms windows and
includes clearing and re-allocating the missing shard. Each shape
needed a stable A/A group. Reported ABBA and BAAB comparisons passed
the 5% same-side elapsed and CPU drift limit.

| Classic GF8 Option recovery | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| 8+1, 128 B, final parity shard missing | −38.18% to −37.66% | −41.28% to −37.41% |
| 16+1, 128 B, final parity shard missing | −34.75% to −33.05% | −33.55% to −31.60% |
| 8+1, 256 B, final parity shard missing | −24.84% to −22.47% | −32.74% to −30.98% |
| 8+1, 257 B, final parity shard missing | −21.91% to −17.63% | −11.35% to −9.11% |
| 8+1, 4 KiB, final parity shard missing | −4.27% to −1.49% | −0.96% to −0.18% |
| 8+1, 128 B, all shards present | +0.03% to +1.61% | −2.34% to +3.75% |
| 8+1, 128 B, first data shard missing | −0.30% to +1.86% | +1.05% to +1.88% |
| 8+1, 128 B, middle data shard missing | −0.62% to +2.00% | −0.76% to +1.13% |
| 8+1, 128 B, ordinary matrix, first data shard missing | −3.44% to −0.64% | −1.07% to +0.20% |

The initial candidate regressed 257 B recovery on Linux. Routing larger
serial shards through generic single-parity recovery resolved that
regression. The 257 B row reports the revised candidate.

At 4 MiB per shard (8+1, final parity missing), Linux elapsed time
changed by −1.03% to −0.07% with one CPU and by −1.55% to +1.28%
with four eligible CPUs and four Rayon threads. Both macOS runs
verified the reconstructed bytes. The default-pool run failed the A/A
gate, and the four-thread rerun had no ABBA or BAAB group that passed
the elapsed and CPU drift limit.

## Reuse short XOR for planned Classic Option recovery

With `fast_one_parity`, the Classic GF8 Option serial executors use the
same short XOR kernel when a validated plan selects one missing shard
up to 256 B. The kernel reads the surviving slices on either side of the
destination and allocates the recovered shard once. Unprepared
interior recovery still validates and builds its plan. Prepared
workspace calls validate the stored erasure layout before recovery.

SIMD-enabled release probes used separate projects and target directories
for the `dbc7cef5` baseline and the candidate. Linux x86_64 used one
pinned logical CPU and Rust 1.100.0. macOS ARM64 used Rust 1.100.1.
The probe checked restored bytes before timing. It cleared and allocated
the missing destination on each call, and prepared workspaces only once
outside the timing loop. Each sample is the median of five 75 ms
windows. Results require a stable A/A group and ABBA or BAAB groups
within 5% same-side elapsed and CPU drift.

| Classic GF8 Option recovery, 128 B per shard | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| 8+1, middle data shard missing | −47.15% to −45.21% | −41.35% to −40.74% |
| 16+1, middle data shard missing | −52.13% to −49.74% | −52.69% to −51.27% |
| 8+1, prepared workspace, middle data shard missing | −53.26% to −52.27% | −48.31% to −45.13% |
| 8+1, prepared workspace, final parity shard missing | −53.81% to −52.89% | −48.13% to −43.72% |
| 8+1, all shards present | −1.15% to +1.23% | −2.48% to −1.05% |
| 8+1, unprepared, first data shard missing | −1.80% to −0.99% | −4.88% to +5.97% |
| 8+1, unprepared, final parity shard missing | −0.35% to +1.74% | −6.35% to −1.85% |
| 8+1, prepared workspace, ordinary matrix control | −4.87% | −0.52% to +3.29% |

For the 257 B prepared middle-data control, elapsed time changed by
−1.09% to +2.54% on Linux and −1.56% to +3.33% on macOS. Linux ordinary
matrix timing used one qualifying comparison from a dedicated rerun.
The initial candidate added overhead when all Linux shards were present.
The final candidate dispatches the short kernel only after a plan
selects an output.

The macOS prepared middle-data range includes a dedicated rerun. The
macOS first-data control had mixed qualified results, and its supplemental
run failed the A/A drift check.

## Reuse short XOR in parallel Option entry points

With Classic GF8 `fast_one_parity`, `reconstruct_opt_with_workspace_par`
and `reconstruct_some_opt` can dispatch directly to short XOR when a
validated plan requests a single erasure of at most 256 B and the
corresponding data or parity stage selects serial execution. This
skips bulk view collection and zero-initializing the new destination.
The validated no-output path records the no-op and returns before
recovery dispatch. When a short XOR path is selected, it records the
same stage-level parallel decision as the bulk executor. The existing bulk executor handles
larger shards and stages that select parallel execution.

Release probes enabled SIMD and used separate Cargo projects and target
directories for the `b187bb2b` baseline and candidate. The timed operation
cleared and allocated the missing shard on each call. Workspace plans were
prepared before timing, while selective calls included plan construction.
The probe checked restored bytes before sampling. Linux x86_64 used
Rust 1.100.0 and one pinned CPU for the small cases. The 4 MiB control used
four eligible CPUs and four Rayon threads. macOS ARM64 used Rust 1.100.1
and a four-thread Rayon pool. Each sample is the median of five 75 ms
windows. Results require a stable A/A group and ABBA or BAAB groups
within 5% same-side elapsed and CPU drift.

| Classic GF8 Option recovery, 8+1 layout | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| 128 B, parallel workspace, data shard missing | Drift check inconclusive | −58.17% to −55.20% |
| 128 B, selective recovery, data shard missing | −57.24% to −56.46% | −50.89% to −47.42% |
| 256 B, parallel workspace, parity shard missing | −40.16% to −38.07% | −54.02% to −52.05% |
| 128 B, selective recovery, parity shard missing | −58.27% | −54.26% to −53.31% |
| 128 B, parallel workspace, all shards present | −8.16% to −6.88% | Drift check inconclusive |
| 128 B, serial workspace control, data shard missing | +1.67% to +4.33% | +0.27% |
| 257 B, parallel workspace boundary control | −0.05% | +0.52% to +2.87% |
| 128 B, ordinary matrix, parallel workspace control | −0.01% to +0.40% | −0.02% to +1.86% |
| 4 MiB, parallel workspace, parallel-policy control | −1.11% to −0.68% | Drift check inconclusive |

The initial candidate added work to the Linux all-present path. Returning
from validated no-output plans before recovery dispatch removed that
regression. Reruns used the same binaries, including a separately pinned
CPU for the Linux 128 B parallel-workspace data case. Timing for that
Linux case and the macOS all-present and 4 MiB cases remained inconclusive
under the drift gate. All workloads restored matching bytes.

## Reuse serial Option recovery above 256 bytes

When a validated Classic GF8 single-parity plan has one requested
output and its stage selects one job, the Option parallel entry points
reuse the serial executor for larger shards. The executor already
handles a single destination directly. Shards up to 256 B continue
to use short XOR. Stages that select parallel execution retain the
bulk executor.

Separate locked release builds of `31373a73` and the candidate used
`simd-accel`; the harness checked complete recovered bytes before
timing. Linux x86_64 used Rust 1.100.0 and macOS ARM64 used Rust 1.100.1.
The single-job cases used an explicit one-job cap. The 4 MiB parallel
control used a four-thread Rayon pool and checked policy selection.
Each sample is the median of five 75 ms windows. Results require a
stable A/A group and at most 5% same-side elapsed and CPU drift.

| Classic GF8 Option recovery, 8+1 layout | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| 257 B, one job, data shard missing | −20.62% to −20.59% | −26.82% to −23.75% |
| 4 KiB, one job, data shard missing | −8.86% to −6.39% | −6.96% to −5.90% |
| 32 KiB, one job, data shard missing | −2.96% to −0.62% | −0.48% to +0.01% |
| 1 MiB, one job, data shard missing | −1.54% to +0.79% | −0.82% to +0.03% |
| 1 MiB, one job, parity shard missing | −1.63% to −0.21% | −0.97% to +1.13% |
| 128 B, short XOR control | −3.93% to +0.50% | −2.62% to +1.50% |
| 128 B, all shards present | −4.93% to +0.74% | Drift check inconclusive |
| 4 MiB, parallel-policy control | −3.20% to −0.30% | −1.73% to +0.79% |

The Linux 257 B and macOS 4 MiB rows use qualifying reruns. The macOS
all-present workload verified the bytes, and its timing did not qualify.

## Skip interior Classic Option recovery plans

With Classic GF8 `fast_one_parity`, the unprepared `reconstruct_opt`
and `reconstruct_data_opt` entries can skip plan construction when only
an interior data shard is missing and the policy selects serial
execution. The existing prefix scan finds the missing index, and the
suffix is fully validated before allocating the output. Shards up to
256 B use short XOR; larger shards use the generic direct single-parity
executor. Short all-present layouts return after matching every shard
length against the first shard.

The release probes used separately compiled baseline and candidate
binaries with `simd-accel`. Each timed call cleared the destination first,
and the probe verified exact recovered bytes before sampling. Small
Linux cases ran on one pinned CPU. The 4 MiB control used four CPUs and
four Rayon threads. macOS used a four-thread Rayon pool. Each sample is
the median of five 75 ms windows. A stable A/A group and at most 5%
same-side elapsed and CPU drift are required.

The baseline was `eaeecc85`. Linux x86_64 used Rust 1.100.0 and macOS
ARM64 used Rust 1.100.1.

| Classic GF8 Option recovery | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| 8+1, 128 B, middle data shard missing | −15.38% to −14.47% | −23.51% to −21.45% |
| 16+1, 128 B, middle data shard missing | −7.80% to −6.53% | −17.53% to −14.76% |
| 8+1, 128 B, data-only middle recovery | −16.30% to −16.08% | −22.70% to −20.74% |
| 8+1, 257 B, middle data shard missing | −12.96% to −9.29% | −10.48% to −8.82% |
| 8+1, 128 B, all shards present | −34.11% to −33.21% | −34.76% to −31.82% |
| 8+1, 128 B, prepared workspace control | −0.44% to +2.10% | +4.04% to +4.34% |
| 8+1, 128 B, ordinary matrix control | −2.91% to +2.87% | +0.92% to +2.64% |
| 8+1, 4 MiB, parallel-policy control | Drift check inconclusive | Drift check inconclusive |

Initial candidates slowed the 257 B Linux control or the all-present
path. Reusing the generic direct executor for larger serial erasures
and checking short all-present layouts before plan dispatch addressed
those regressions. The macOS 128 B middle-data result uses a qualifying
rerun. The 4 MiB workload verified exact recovered bytes on both hosts,
and its timing did not qualify.

## Validate combined Classic Option recovery

The combined candidate uses the direct Classic GF8 single-parity
executor for one-job Option recovery and avoids scoped plans for eligible
unprepared interior erasures. Short all-present layouts validate each
shard length before returning. Short XOR recovery inlines the binding
of survivor slices around the missing shard at its callers.

The baseline is `31373a73`. Both release binaries were built independently
with SIMD and matching dependency locks. The probe checked exact restored
bytes before timing. It cleared and allocated the missing slot inside the
timed calls and prepared workspace plans outside them. Small Linux cases
ran pinned to one logical CPU. The 4 MiB parallel control used four eligible
CPUs on Linux and four Rayon threads on both platforms. Each sample is the
median of five 75 ms windows. The table includes only runs with an A/A group
and ABBA or BAAB comparisons within the 5% elapsed and CPU drift limit.

| Classic GF8 Option recovery | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| 8+1, 128 B, middle data shard missing | −16.75% to −14.90% | −22.51% to −18.22% |
| 16+1, 128 B, middle data shard missing | −10.58% to −8.39% | −18.23% to −16.71% |
| 8+1, 257 B, middle data shard missing | Drift check inconclusive | Drift check inconclusive |
| 8+1, 128 B, all shards present | −33.69% | −35.54% |
| 8+1, 257 B, prepared workspace, one-job policy | Drift check inconclusive | −26.04% |
| 8+1, 4 KiB, prepared workspace, one-job policy | −9.11% to −5.88% | −8.60% to −5.77% |
| 8+1, 128 B, serial prepared workspace control | −3.92% to −2.26% | Drift check inconclusive |
| 8+1, 128 B, ordinary-matrix control | −0.56% to +4.21% | +0.64% |
| 8+1, 4 MiB, parallel-policy control | −0.70% to +24.15% | Drift check inconclusive |

On macOS, the serial prepared workspace comparison against the old
main had no qualifying A/A group. A separate comparison against
`7dc92830`, with the survivor-binding change as the runtime difference,
passed the drift checks and reduced elapsed time by 1.59% to 2.46%
for 8+1 and 128 B.

The Linux 4 MiB parallel comparison initially ranged from +1.11% to
+24.15% across two qualifying comparisons. A dedicated rerun with a
different set of four pinned CPUs ranged from −0.70% to +1.35%.
The initial slowdown did not reproduce in the rerun. macOS checked
the exact recovered bytes for this size, and timing did not qualify.

## Reuse validated inputs in parallel workspace verification

`verify_with_workspace_par` checks shard counts and lengths before
preparing the parity workspace. Ordinary Classic matrix verification
then enters the shared verification implementation directly. That
avoids the second public-entry check of the input shards and the
prepared parity buffers. The caller-provided buffer API validates
its buffer and input lengths at its entry.

The baseline was `bc84c0d4`. Independent release builds enabled SIMD
and used matching dependency locks. The probe prepared workspaces
outside timing and checked true or false verification results before
sampling. Linux x86_64 used Rust 1.100.0, with one logical CPU for the
small cases and four eligible CPUs for the parallel control.
macOS ARM64 used Rust 1.100.1. The parallel control used a four-thread
Rayon pool on both systems. The median of five 75 ms windows forms a
sample. Reported comparisons require a stable A/A group and at most
5% same-side elapsed and CPU drift.

| Parallel verification workload | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| Classic 8+2, 128 B, prepared workspace | −7.11% | −4.02% to −2.24% |
| Classic 16+2, 128 B, prepared workspace | Drift check inconclusive | −5.08% to −1.51% |
| Classic 8+2, 128 B, prepared workspace, corrupted parity | −8.76% to −4.06% | −3.98% to −3.64% |
| Classic 8+2, 128 B, caller-provided buffer control | +0.56% to +2.39% | −2.81% to −1.61% |
| Classic 8+2, 128 B, ordinary verify control | Drift check inconclusive | −1.68% to −1.37% |
| Classic 8+1, 128 B, XOR workspace control | −0.39% to +4.20% | −0.36% to +0.35% |
| Leopard GF16 8+2, 1 KiB, prepared workspace control | −1.30% to −0.97% | −0.93% to −0.16% |
| Classic 8+2, 1 MiB, parallel-policy control | −2.95% to −0.79% | −0.01% |

Linux's 8+2 prepared-workspace result for valid 128 B shards comes from
one qualifying comparison. The Linux 16+2 workspace and ordinary
verification timing remained inconclusive after reruns. Restricting
direct workspace dispatch to Classic removed the slowdown observed in
the initial Leopard GF16 workspace candidate. Both platforms passed
the parallel verification regression tests, including invalid lengths,
scratch reuse, and corruption detection.

## Reuse shard lengths when preparing verify workspaces

Serial and parallel workspace verification use the first shard length
as both the reference for input validation and the size of parity
scratch. The workspace accepts the required shard count and matching
nonzero lengths before preparing scratch. Ordinary Classic parallel
workspace verification then passes the validated shard length and
prepared parity buffers directly to the matrix encoder. The public
parallel encoding and caller-buffer verification entries validate
the buffers they receive.

The release comparison used `05cce59e` and the candidate in separate
Cargo projects and target directories with SIMD enabled. The merged
main commit `964232cc` has the same source tree as the measured baseline. Linux x86_64
used Rust 1.100.0 and one pinned CPU for the short cases. macOS ARM64
used Rust 1.100.1. The 1 MiB control used a four-thread Rayon pool
with four eligible CPUs on Linux. The probe prepared the workspace
before timing and checked the expected result, including false when
parity was corrupted. A sample is the median of five 75 ms windows.
Reported comparisons require a stable A/A group and at most 5%
same-side elapsed and CPU drift.

| Verification workload | Linux x86_64 elapsed change | macOS ARM64 elapsed change |
| --- | ---: | ---: |
| Classic 8+2, 64 B, parallel workspace | −6.83% to −4.46% | −4.75% to −3.43% |
| Classic 16+2, 128 B, parallel workspace | −7.27% to −4.38% | −2.10% to −1.33% |
| Classic 8+2, 128 B, prepared workspace, corrupted parity | −18.69% to −9.51% | −3.83% to −2.45% |
| Classic 8+2, 128 B, caller-provided buffer control | −5.80% to −4.20% | +1.12% to +1.18% |
| Classic 8+2, 128 B, serial workspace | −10.53% to −8.61% | −0.66% to +1.00% |
| Classic 8+1, 128 B, XOR workspace control | −4.95% to +1.82% | −1.90% to −1.52% |
| Leopard GF16 8+2, 1 KiB, prepared workspace control | Drift check inconclusive | −0.06% to +0.12% |
| Classic 8+2, 1 MiB, parallel-policy control | −0.64% to +0.66% | −0.17% to +1.84% |

The Linux Leopard comparison did not pass its baseline drift check.
The Linux 1 MiB row contains two qualifying comparisons and the
macOS row uses a qualifying rerun. Both platforms passed the
verification workspace regressions and the published 9.0.0 exact
parity and bidirectional decoding catalog.
