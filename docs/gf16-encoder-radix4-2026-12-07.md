# Leopard GF16 encoder radix-4 groups

The encoder rounds the parity count up to a power of two, `m`, and reserves
all `m` work lanes. Every radix-4 block starts at a multiple of its span,
which divides `m`. Each block now borrows its complete range once and splits it into
four disjoint slices. The encoder iterates over corresponding lanes and
selects the forward or inverse butterfly at compile time.

A partially filled input group still initializes its padding before
the transform. The forward transform uses the configured parity count and
its original schedule. The same element operations and coefficients produce
the same shard bytes.

## Measurements

The native macOS ARM64 comparison used baseline `7d3f8a2c`, Rust 1.100.1
release builds with `simd-accel`, and one worker. The two codec versions
ran in one process with retained parity buffers and the same input bytes.
The baseline package version was set to `9.1.1` in the temporary benchmark
copy so Cargo could link both revisions. The probe compared all parity bytes
before and after timing.

The probe ran 80 to 96 alternating ABBA and BAAB rounds per workload without
CPU pinning. Each phase encoded 2,048 times for 64 B shards, 12 times for the
64 KiB + 64 B case, and twice for the 1 MiB case. Elapsed time and Darwin
thread CPU time are reported in mean microseconds per call. The change
compares the two B means with the two A means. All reported rows stayed
within the 5% drift gate. Separate-process trials exceeded the drift gate.

| Metric | Build | Workload | A1 µs | B1 µs | B2 µs | A2 µs | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| CPU | `std` | 10+4 encoding, 64 B | 0.821 | 0.808 | 0.814 | 0.824 | −1.38% |
| Elapsed | `std` | 10+4 encoding, 64 B | 0.831 | 0.822 | 0.826 | 0.833 | −0.99% |
| CPU | `std` | 16+8 encoding, 64 B | 1.378 | 1.334 | 1.339 | 1.344 | −1.76% |
| Elapsed | `std` | 16+8 encoding, 64 B | 1.385 | 1.342 | 1.347 | 1.353 | −1.78% |
| CPU | `std` | 16+7 encoding, 64 KiB + 64 B | 192.355 | 192.418 | 192.612 | 192.434 | +0.06% |
| Elapsed | `std` | 16+7 encoding, 64 KiB + 64 B | 193.554 | 193.500 | 193.983 | 193.878 | +0.01% |
| CPU | `std` | 16+8 encoding, 1 MiB | 3549.745 | 3558.523 | 3562.422 | 3577.259 | −0.09% |
| Elapsed | `std` | 16+8 encoding, 1 MiB | 3610.054 | 3605.640 | 3606.308 | 3630.556 | −0.40% |
| CPU | `no_std` | 16+8 encoding, 64 B | 1.449 | 1.387 | 1.446 | 1.409 | −0.89% |
| Elapsed | `no_std` | 16+8 encoding, 64 B | 1.453 | 1.393 | 1.449 | 1.413 | −0.81% |
| CPU | `no_std` | 16+8 encoding, 1 MiB | 3277.064 | 3298.643 | 3265.575 | 3296.499 | −0.14% |
| Elapsed | `no_std` | 16+8 encoding, 1 MiB | 3298.051 | 3312.801 | 3279.935 | 3306.134 | −0.17% |
