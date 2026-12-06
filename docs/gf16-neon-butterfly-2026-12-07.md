# Fused GF16 butterflies on AArch64

On little-endian AArch64, the GF16 codec reuses the NEON nibble multiplier
to update both lanes of a radix-2 butterfly in one pass. The forward
butterfly multiplies and accumulates before updating the second lane.
The inverse butterfly updates the second lane before multiplying.
Each vector iteration processes 16 elements. The scalar tail follows
the same operation order, and the modulus sentinel uses the existing
XOR shortcut.

## Measurements

The macOS ARM64 probe compared baseline `80a913f9` with the candidate in
one process. Both used Rust 1.100.1, release settings, and `simd-accel`.
The `std` and `no_std` builds ran separately with one worker each.
Encodes and recoveries reused their shard buffers and checked the output
bytes. The wide cold recovery rotated 64 erasure masks and requested
two shards. The remaining recovery cases reused one mask.

The probe alternated ABBA and BAAB batches. Times are mean microseconds
per operation. The reported rows passed the 5% same-side drift gate.

| Build | Workload | Baseline µs | Candidate µs | Elapsed change | Thread CPU change |
| --- | --- | ---: | ---: | ---: | ---: |
| `std` | 10+4 encoding, 64 B | 0.451 | 0.442 | −2.00% | −2.00% |
| `std` | 16+8 encoding, 64 B | 0.832 | 0.810 | −2.68% | −2.69% |
| `std` | 16+8 encoding, 1 MiB | 2533.067 | 2108.705 | −16.75% | −16.74% |
| `std` | 10+4 recovery, 64 B | 1.292 | 1.237 | −4.27% | −4.27% |
| `std` | 16+8 recovery, 64 B | 2.555 | 2.422 | −5.21% | −5.20% |
| `std` | 15+7 recovery, 64 KiB + 64 B | 437.960 | 390.198 | −10.91% | −10.91% |
| `std` | 40+16 recovery, 64 KiB | 1087.417 | 950.184 | −12.62% | −12.61% |
| `std` | 16+8 recovery, 1 MiB | 6965.818 | 6193.072 | −11.09% | −11.09% |
| `std` | 16,378+8 cold recovery, 64 B | 3894.409 | 3734.482 | −4.11% | −4.12% |
| `no_std` | 16+8 encoding, 64 B | 0.924 | 0.896 | −3.07% | −3.09% |
| `no_std` | 16+8 encoding, 1 MiB | 2540.364 | 2112.862 | −16.83% | −16.83% |
| `no_std` | 16+8 recovery, 64 B | 7.897 | 7.730 | −2.11% | −2.05% |
| `no_std` | 16+8 recovery, 1 MiB | 7312.727 | 6484.499 | −11.33% | −11.32% |
| `no_std` | 16,378+8 cold recovery, 64 B | 4407.103 | 4229.089 | −4.04% | −4.03% |

## Compatibility

The butterfly regression compares forward and inverse outputs with
scalar arithmetic for every multiplier. It varies lane length around
the vector boundary, uses unaligned slices, and checks the surrounding
elements. The release probe checks exact parity and cross-decodes
between the published codec and the candidate.

## Shared tables in radix-4 butterflies

In the little-endian AArch64 codec, the two cross-pair butterflies in
a radix-4 block share a multiplier and a NEON lookup table. The forward
stage applies the shared table to lanes A and C, then B and D. The inverse
stage processes those pairs in reverse order. Each pair still updates
only its own lanes. The modulus sentinel follows the XOR shortcut, and
lanes shorter than a SIMD block use the existing scalar path.

The ARM64 paired benchmark used baseline `26c6b24b`, Rust 1.100.1,
`simd-accel`, and the ABBA/BAAB method above. It measured `std` and
`no_std` separately. The cold wide workload recovered two outputs while
rotating 64 erasure masks. Every reported row passed the 5% drift gate.

| Build | Workload | Baseline µs | Candidate µs | Elapsed change | Thread CPU change |
| --- | --- | ---: | ---: | ---: | ---: |
| `std` | 10+4 encoding, 64 B | 0.452 | 0.398 | −11.78% | −11.78% |
| `std` | 16+8 encoding, 64 B | 0.789 | 0.720 | −8.82% | −8.82% |
| `std` | 16+8 encoding, 1 MiB | 2074.846 | 2073.840 | −0.05% | −0.04% |
| `std` | 10+4 recovery, 64 B | 1.245 | 1.210 | −2.87% | −2.89% |
| `std` | 16+8 recovery, 64 B | 2.453 | 2.235 | −8.91% | −8.93% |
| `std` | 15+7 recovery, 64 KiB + 64 B | 395.700 | 394.643 | −0.27% | −0.29% |
| `std` | 40+16 recovery, 64 KiB | 962.233 | 965.275 | +0.32% | +0.14% |
| `std` | 16+8 recovery, 1 MiB | 6228.972 | 6254.869 | +0.42% | +0.37% |
| `std` | 16,378+8 cold recovery, 64 B | 3758.226 | 3330.474 | −11.38% | −11.38% |
| `no_std` | 16+8 encoding, 64 B | 0.874 | 0.819 | −6.37% | −6.36% |
| `no_std` | 16+8 encoding, 1 MiB | 2083.948 | 2082.653 | −0.06% | −0.07% |
| `no_std` | 16+8 recovery, 64 B | 7.411 | 7.245 | −2.24% | −2.23% |
| `no_std` | 16+8 recovery, 1 MiB | 6336.683 | 6334.488 | −0.03% | −0.05% |
| `no_std` | 16,378+8 cold recovery, 64 B | 4105.940 | 3617.609 | −11.89% | −11.90% |

## One NEON table load for 64-byte lanes

When each work lane is 64 bytes, the two same-coefficient butterflies
use one NEON kernel invocation. It loads eight vector lookup tables
once and reuses them for both pairs across two 16-element iterations.
The two pairs operate on disjoint lanes. Larger lane lengths keep the
per-pair vector loops, including the existing scalar remainder handling.

This comparison uses baseline `d45d660c` on macOS ARM64 with Rust
1.100.1 and the single-worker ABBA/BAAB setup described above. The probe
compared parity bytes and recovered shard contents for both builds.
Times are mean microseconds per operation. Each row passed the 5%
drift gate for both elapsed and thread CPU time.

| Build | Workload | Baseline µs | Candidate µs | Elapsed change | Thread CPU change |
| --- | --- | ---: | ---: | ---: | ---: |
| `std` | 10+4 encoding, 64 B | 0.391 | 0.389 | −0.48% | −0.48% |
| `std` | 16+8 encoding, 64 B | 0.744 | 0.746 | +0.31% | +0.31% |
| `std` | 16+8 encoding, 1 MiB | 2189.064 | 2196.706 | +0.35% | +0.27% |
| `std` | 10+4 recovery, 64 B | 1.155 | 1.166 | +0.88% | +0.88% |
| `std` | 16+8 recovery, 64 B | 2.304 | 2.276 | −1.21% | −1.20% |
| `std` | 15+7 recovery, 64 KiB + 64 B | 413.108 | 412.836 | −0.07% | −0.07% |
| `std` | 40+16 recovery, 64 KiB | 1016.352 | 1018.877 | +0.25% | +0.24% |
| `std` | 16+8 recovery, 1 MiB | 6647.760 | 6675.019 | +0.41% | +0.40% |
| `std` | 16,378+8 cold recovery, 64 B | 3338.703 | 3276.977 | −1.85% | −1.85% |
| `no_std` | 16+8 encoding, 64 B | 0.828 | 0.817 | −1.40% | −1.41% |
| `no_std` | 16+8 encoding, 1 MiB | 2191.344 | 2187.066 | −0.20% | −0.21% |
| `no_std` | 16+8 recovery, 64 B | 7.963 | 7.893 | −0.87% | −0.84% |
| `no_std` | 16+8 recovery, 1 MiB | 6736.806 | 6770.746 | +0.50% | +0.50% |
| `no_std` | 16,378+8 cold recovery, 64 B | 4973.641 | 4586.340 | −7.79% | −7.77% |
