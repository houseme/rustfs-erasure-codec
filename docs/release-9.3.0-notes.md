# rustfs-erasure-codec 9.3.0

This minor release focuses on Classic matrix setup, short shards and recovery.
Existing callers can keep their codec options, shard order and stored parity.

## Highlights

- Classic Vandermonde construction reuses matrix storage. Recovery plans
  reuse the erasure list when the request covers all missing data or shards.
- Incremental updates check destination views before writing and skip
  unchanged chunks in the matrix path.
- On supported x86-64 CPUs, the GF8 encoder shares input loads across the
  two parity rows of a 4+2 stripe. GFNI + AVX2 handles 225–256 byte rows in
  a single chunk, and AVX-512 specializes 64-byte recovery. Short and
  unaligned tails stay within the input and output slices.

## Upgrading from 9.2.1

Set `rustfs-erasure-codec = "9.3.0"` in the application manifest. The default
build still enables `std`. SIMD remains opt-in through `simd-accel` or the
individual backend features. The WASM companion follows its own versioning.

No data migration is required for the same codec family, matrix and shard
layout. Applications with custom matrices should retain their exact coefficients
and exercise recovery against existing parity before rolling out.

## Validation

The [compatibility probe](../scripts/release-compatibility/README.md) compares
parity and bidirectional recovery against the published 9.0.0 baseline.
The [benchmark methodology](benchmark-methodology.md) describes separate
measurements for tail lengths, recovery and CPU backends. Results depend on
the workload and CPU. Controlled performance acceptance runs independently
of the [publication workflow](../.github/workflows/ci.yml).

[Detailed changelog](../CHANGELOG.md#930)
