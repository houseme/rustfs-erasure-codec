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
