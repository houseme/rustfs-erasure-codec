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
