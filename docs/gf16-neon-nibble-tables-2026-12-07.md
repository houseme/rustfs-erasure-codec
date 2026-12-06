# GF16 nibble tables on AArch64

The little-endian AArch64 GF16 codec builds each nibble table from four
basis products. Multiplication by a fixed field element is linear under XOR,
so the other entries are XOR combinations of the basis products. Across
the four nibble positions this reduces nonzero log/exp products from 60 to
16. Encoding, fused decode conversion, and butterfly multiplication use
the same table layout and coefficients.

## Measurements

The macOS ARM64 probe compared baseline `40af35ac` and the candidate in
one process. Each used Rust 1.100.1, release settings, and `simd-accel`.
The `std` and `no_std` builds ran separately with one worker each. Encodes
and recoveries reused shard buffers and checked the output bytes. The
wide cold-recovery case requested two outputs and rotated 64 erasure
masks. The remaining recovery cases reused one mask.

The probe alternated ABBA and BAAB batches. Times are mean microseconds
per operation. All reported rows passed the 5% same-side drift gate.

| Build | Workload | Baseline µs | Candidate µs | Elapsed change | Thread CPU change |
| --- | --- | ---: | ---: | ---: | ---: |
| `std` | 10+4 encoding, 64 B | 0.525 | 0.447 | −14.84% | −14.85% |
| `std` | 16+8 encoding, 64 B | 1.047 | 0.833 | −20.46% | −20.46% |
| `std` | 16+8 encoding, 1 MiB | 2533.909 | 2527.356 | −0.26% | −0.27% |
| `std` | 10+4 recovery, 64 B | 1.547 | 1.303 | −15.76% | −15.77% |
| `std` | 16+8 recovery, 64 B | 3.151 | 2.652 | −15.84% | −15.90% |
| `std` | 15+7 recovery, 64 KiB + 64 B | 459.697 | 456.367 | −0.72% | −0.74% |
| `std` | 40+16 recovery, 64 KiB | 1129.088 | 1124.627 | −0.40% | −0.40% |
| `std` | 16+8 recovery, 1 MiB | 7251.829 | 7230.764 | −0.29% | −0.30% |
| `std` | 16,378+8 cold recovery, 64 B | 4987.740 | 4059.078 | −18.62% | −18.62% |
| `no_std` | 16+8 encoding, 64 B | 1.098 | 0.922 | −16.01% | −16.01% |
| `no_std` | 16+8 encoding, 1 MiB | 2550.522 | 2545.459 | −0.20% | −0.22% |
| `no_std` | 16+8 recovery, 64 B | 8.728 | 7.864 | −9.90% | −9.90% |
| `no_std` | 16+8 recovery, 1 MiB | 7318.493 | 7309.529 | −0.12% | −0.13% |
| `no_std` | 16,378+8 cold recovery, 64 B | 5702.857 | 4399.980 | −22.85% | −22.84% |

## Compatibility

The nibble-table test compares every entry with direct field multiplication
for all multipliers. The fused conversion tests also compare both directions
against the reference. The release probe checks exact parity and cross-decodes
between the published codec and the candidate.

## Cached basis logarithms

The little-endian AArch64 GF16 table initialization gathers the 16 fixed
basis logarithms from the generated log table into a 32-byte array. Each
NEON nibble-table build reads those contiguous values, adds the current
multiplier logarithm, and reads the corresponding exponent products.
The same builder serves the conversion and butterfly kernels.

The paired ARM64 probe used baseline `9f2728fe`, Rust 1.100.1 release
builds with `simd-accel`, and the ABBA/BAAB procedure above. All table
rows passed the 5% same-side drift gate.

| Build | Workload | Baseline µs | Candidate µs | Elapsed change | Thread CPU change |
| --- | --- | ---: | ---: | ---: | ---: |
| `std` | 10+4 encoding, 64 B | 0.410 | 0.410 | −0.08% | −0.10% |
| `std` | 16+8 encoding, 64 B | 0.767 | 0.770 | +0.42% | +0.41% |
| `std` | 16+8 encoding, 1 MiB | 2364.004 | 2359.282 | −0.20% | −0.20% |
| `std` | 10+4 recovery, 64 B | 1.152 | 1.153 | +0.14% | +0.14% |
| `std` | 16+8 recovery, 64 B | 2.321 | 2.309 | −0.51% | −0.54% |
| `std` | 15+7 recovery, 64 KiB + 64 B | 408.091 | 408.927 | +0.20% | +0.22% |
| `std` | 40+16 recovery, 64 KiB | 1048.091 | 1048.408 | +0.03% | +0.01% |
| `std` | 16+8 recovery, 1 MiB | 6865.860 | 6883.868 | +0.26% | +0.25% |
| `std` | 16,378+8 cold recovery, 64 B | 3582.954 | 3566.839 | −0.45% | −0.44% |
| `no_std` | 16+8 encoding, 64 B | 0.824 | 0.848 | +3.00% | +2.99% |
| `no_std` | 16+8 encoding, 1 MiB | 2230.250 | 2235.589 | +0.24% | +0.24% |
| `no_std` | 16+8 recovery, 64 B | 8.089 | 7.525 | −6.97% | −6.98% |
| `no_std` | 16+8 recovery, 1 MiB | 6764.059 | 6769.461 | +0.08% | +0.09% |
| `no_std` | 16,378+8 cold recovery, 64 B | 5036.461 | 3704.571 | −26.44% | −26.45% |

A separate `no_std` ABBA run built both executables from the same source
and target paths. For 16+8 warm recovery with 64 B shards, the mean
elapsed time changed from 7.609 µs to 7.519 µs (−1.18%).
Thread CPU time changed by −1.20%. Both sides stayed within 5% drift.
The separate-executable wide trials exceeded that drift limit. The wide
figures in the table describe the paired executable.
