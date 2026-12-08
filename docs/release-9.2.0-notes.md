# 9.2.0 release notes

## Highlights

- Add the GF8 `StreamCodec` and block streaming split, join and data
  recovery APIs. Callers can reuse stream state and configure the input
  and output I/O policies independently.
- Extend indexed coding and progressive recovery for interoperability with
  `klauspost/reedsolomon`. Add PAR1 matrix construction and configure
  parallel shard and job-size thresholds through the codec builder.
- Reduce Leopard GF16 FFT planning and scratch overhead. Reuse plans and
  work buffers across eligible layouts, and bound scratch used for
  striped verification.
- Accelerate Classic GF8 short single-parity recovery in direct,
  prepared-workspace and selective APIs. Keep larger shards on the
  existing recovery kernels and apply the configured parallel policy.
- Preserve strict validation for empty and unequal-length shards,
  workspace format mismatches and requested output masks.

## Compatibility

The library keeps Classic and Leopard as distinct encoding formats.
Applications that persist shards should retain the original codec family,
matrix configuration and shard layout. Re-run application-level GET,
PUT and recovery tests when updating the crate in RustFS.

The standard release gate checks the version and packaged source, requires
the cross-platform CI matrix and verifies source-bound performance evidence.
Separate Linux x86_64 and macOS ARM64 microbenchmarks document the covered
layouts, control cases and drift limits.

[Detailed changelog](../CHANGELOG.md#920) ·
[Performance measurements](gf16-fft-final-pairs-2026-12-07.md) ·
[Release evidence procedure](release-evidence.md)
