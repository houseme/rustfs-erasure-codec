# Leopard GF16 decoder radix-4 work blocks

The decoder plan schedules complete radix-4 blocks within the power-of-two
work layout. Each FFT or IFFT block validates and borrows its contiguous
range once. The butterfly loop derives four disjoint lane slices from the
checked range and uses the active prefix of each lane. A short final chunk
keeps the full workspace stride. Direction is selected at compile time.

Padding initialization, recovery target pruning, and field coefficients
follow the original plan. Both serial and parallel recovery use this loop.
The transform borrows the existing workspace and requires no new allocation.

## Measurements

The paired macOS ARM64 comparison used baseline `4aba081b` and Rust 1.100.1
release builds with `simd-accel`. Both revisions ran in the same process
with one worker, retained buffers, and the same input shards. The temporary
baseline package version was set to `9.1.1` so Cargo could link both revisions.

Each round alternated ABBA and BAAB. The probe ran 48 to 80 rounds per
workload and used 1,024 calls per 64 B phase for the small layouts, two for
the wide layout, eight for the short-tail case, and one for the 1 MiB case.
The mask marked one data shard and one parity shard missing, then requested
only the data shard. The probe overwrote its original contents before recovery
and checked the recovered bytes and presence flags.

The table shows mean microseconds per operation for elapsed time and Darwin
thread CPU time. The change compares the mean of B1 and B2 with the mean
of A1 and A2. Rows with more than 5% drift on either side were excluded.
The first wide-layout run exceeded the drift gate. The table uses its repeat.

| Metric | Build | Workload | A1 µs | B1 µs | B2 µs | A2 µs | Change |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| CPU | `std` | 10+4 recovery, 64 B | 1.902 | 1.848 | 1.893 | 1.927 | −2.31% |
| Elapsed | `std` | 10+4 recovery, 64 B | 1.909 | 1.854 | 1.899 | 1.932 | −2.28% |
| CPU | `std` | 16+8 recovery, 64 B | 4.495 | 4.372 | 4.387 | 4.441 | −1.98% |
| Elapsed | `std` | 16+8 recovery, 64 B | 4.593 | 4.468 | 4.479 | 4.536 | −2.00% |
| CPU | `std` | 16+7 recovery, 64 KiB + 64 B | 638.388 | 639.140 | 633.493 | 638.446 | −0.33% |
| Elapsed | `std` | 16+7 recovery, 64 KiB + 64 B | 645.433 | 645.512 | 638.875 | 645.113 | −0.48% |
| CPU | `std` | 16+8 recovery, 1 MiB | 10408.164 | 10395.776 | 10420.368 | 10425.608 | −0.08% |
| Elapsed | `std` | 16+8 recovery, 1 MiB | 10456.589 | 10451.958 | 10467.130 | 10472.787 | −0.05% |
| CPU | `std` | 8,190+4 recovery, 64 B | 2458.500 | 2421.843 | 2401.509 | 2384.263 | −0.40% |
| Elapsed | `std` | 8,190+4 recovery, 64 B | 2469.271 | 2433.053 | 2411.171 | 2397.599 | −0.47% |
| CPU | `no_std` | 16+8 recovery, 64 B | 11.529 | 11.312 | 11.336 | 11.490 | −1.61% |
| Elapsed | `no_std` | 16+8 recovery, 64 B | 11.617 | 11.433 | 11.412 | 11.564 | −1.45% |
| CPU | `no_std` | 16+8 recovery, 1 MiB | 9264.609 | 9227.730 | 9253.084 | 9218.344 | −0.01% |
| Elapsed | `no_std` | 16+8 recovery, 1 MiB | 9306.239 | 9269.582 | 9305.840 | 9266.771 | +0.01% |
