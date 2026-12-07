# GF16 no_std decode scratch

GF16 decoding previously allocated one `u16` scratch lane per workspace even
when the library was built without `std`. The no_std input/output conversions
already use fused scalar or NEON kernels, and the decode FFT functions do not
use their scratch argument. The no_std workspace now supplies an empty scratch
buffer. The std fallback, workspace reuse and retention limit are unchanged;
public APIs and encoded bytes are unchanged.

## Allocation evidence

The [probe](../benchmarks/gf16-nostd-scratch/2026-11-01/cold-allocation-probe.rs)
uses a std test harness with the codec built with `--no-default-features`, a
10+4 GF16 codec, four missing shards and a fresh thread per measurement. It
counts allocations during reconstruction, including allocations unrelated to
scratch. To reproduce, copy it to `tests/cold_scratch_probe.rs` in an isolated
checkout and run `cargo test --release -p rustfs-erasure-codec
--no-default-features --test cold_scratch_probe -- --nocapture --test-threads=1`.
Native AArch64 and x86 measurements gave the same counts. For each
case the candidate removed one allocation:

| Shard size | Option calls before → after | Slot calls before → after | Bytes saved per call |
| --- | ---: | ---: | ---: |
| 8 KiB | 14 → 13 | 10 → 9 | 8,192 |
| 64 KiB | 14 → 13 | 10 → 9 | 65,536 |
| 1 MiB | 14 → 13 | 10 → 9 | 65,536 |

The reduction is bounded by the decode chunk size. These numbers do not claim
zero allocations or a measured no_std latency improvement. `Option` output
allocations and other reconstruction allocations remain.

## Standard-build performance guard

Changes to std workspace allocation were considered separately and rejected.
One [lazy-scratch prototype](../benchmarks/gf16-nostd-scratch/2026-11-01/lazy-std-gfni.json)
materially slowed some GFNI recovery workloads. A different conditional-scratch
prototype had an approximately 22–26% GFNI encode slowdown in the [longer
follow-up](../benchmarks/gf16-nostd-scratch/2026-11-01/conditional-std-encode-gfni-focused.json).
The cause of that encoding effect was not established. Neither std prototype
is included in this change.

The no_std-only candidate was also screened with std enabled, using baseline and
candidate built at the same source and target paths on an x86-64 Linux VM,
with the GFNI backend selected and four Rayon workers. A shared lock and guest
CPUs 8–15 were reserved; monitoring saw no competing heavy process and the
reservation was restored afterward. Physical-host isolation was not verified.
A1/B1/B2/A2 uses the average of the two Criterion means on each side; negative
percentages mean lower latency. Baseline drift did not gate the screen.

* [Recovery](../benchmarks/gf16-nostd-scratch/2026-11-01/std-recovery-gfni.json):
  16 cases across 10+4 and 16+8, 64 KiB and 1 MiB shards, one and four
  missing shards, and Option and retained-slot entry points; ten samples,
  0.2 s warmup and 0.6 s requested measurement. Changes ranged from −2.91%
  to +0.55%. The recovery benchmark candidate differs from the final source
  only by a no_std Clippy allowance on the existing `Vec` argument.
* [Encode](../benchmarks/gf16-nostd-scratch/2026-11-01/std-encode-gfni.json):
  four cases across 10+4 and 16+8, 64 KiB and 1 MiB shards; 20 samples,
  0.5 s warmup and 2 s requested measurement. Changes ranged from −0.85% to
  +1.80%; the latter case had −4.25% A1-to-A2 baseline drift.

These measurements guard the tested std workloads; they do not establish a
speedup or guarantee performance on other machines and configurations.

## Compatibility

The no_std GF16 tests exercise an empty conversion scratch on native AArch64
and x86. The pinned 9.0.0/9.1.0 compatibility probe passed 126 old/new checks
on native AArch64 and WASM, with Cargo feature trees checked to ensure neither
codec enabled `std`. The AArch64 no_std library suite passed 281 tests. The standard release
probe passed 200 parity and bidirectional cross-decoding configurations, 200
historical non-fast cases, 36 large GF8 cases and 12 6+2 cases. The
all-features codec tests, formatting and all-target all-feature Clippy checks
also passed on AArch64. The std cache policy and its existing lifecycle tests
remain in place.

## Standard AArch64 fused workspace

The little-endian AArch64 decoder uses a fused NEON kernel for input
conversion and multiplication and for output scaling and conversion. Its
standard build now supplies an empty conversion buffer in both serial and
parallel recovery. The workspace cache charges the actual lanes allocated.

A 40+16 layout uses 64 transform lanes. With 64 KiB chunks, those lanes
occupy exactly 4 MiB, so the workspace fits the per-thread cache. The
earlier allocation included a separate 64 KiB conversion buffer and
exceeded that limit. Workspaces above the cap remain transient.

The allocation probe used Rust 1.100.1 release builds and baseline
`98006f5d`. It initialized the field tables, reused caller-owned shard
buffers and counted allocation and reallocation requests during recovery.
The warm row ran a recovery before the measured call.

| Operation | Baseline requests | Candidate requests | Baseline bytes | Candidate bytes |
| --- | ---: | ---: | ---: | ---: |
| 16+8 cold recovery, 64 KiB | 12 | 11 | 2,230,996 | 2,165,460 |
| 40+16 warm recovery, 64 KiB | 5 | 3 | 4,326,328 | 66,488 |

Timing used paired ABBA and BAAB rounds in one ARM64 process with one
worker and `simd-accel`. The probe checked recovered shard bytes. All rows
passed the 5% same-side drift gate.

| Workload | Baseline µs | Candidate µs | Elapsed change | Thread CPU change |
| --- | ---: | ---: | ---: | ---: |
| 10+4 recovery, 64 B | 1.524 | 1.514 | −0.61% | −0.62% |
| 16+8 recovery, 64 B | 3.087 | 3.075 | −0.40% | −0.42% |
| 15+7 recovery, 64 KiB + 64 B | 444.248 | 444.996 | +0.17% | +0.16% |
| 16+8 recovery, 1 MiB | 7050.730 | 7047.783 | −0.04% | −0.05% |
| 16,378+8 cold recovery, 64 B | 4904.500 | 4902.305 | −0.04% | +0.02% |
| 40+16 warm recovery, 64 KiB | 1111.790 | 1095.394 | −1.47% | −1.47% |
| 40+16 warm recovery, 128 KiB + 64 B | 2244.706 | 2226.188 | −0.82% | −0.82% |

## Compact locator storage

The `no_std` GF16 decoder sizes locator storage to the selected
algorithm. A sparse plan stores its active prefix inline when it fits
in 256 values. A bounded transform initializes space for two
transform-width ranges and uses the second range for spectrum scratch.
A full-field transform computes directly in a 65,536-value heap buffer.
Each plan exposes only the active locator prefix to recovery. The
bounded and full-field paths retain their backing capacity until recovery
finishes, then release it. Storage that exceeds the inline capacity adds
one heap allocation per plan in place of the fixed stack array.

The baseline was `7535ffa2`. The macOS ARM64 probes used Rust 1.100.1
release builds with `simd-accel` and one worker. Same-process trials
alternated ABBA and BAAB batches. The separate-executable trials built
both variants from the same source and target paths and ran in ABBA
order. The probes checked recovered bytes, and every reported row
passed the 5% same-side drift gate. Small cases requested one data
shard. The wide cold case requested two data shards and rotated
64 erasure patterns.

| `no_std` recovery, same process | Baseline µs | Candidate µs | Elapsed change |
| --- | ---: | ---: | ---: |
| 10+4, 64 B | 5.681 | 0.680 | −88.03% |
| 16+8, 64 B | 6.180 | 1.373 | −77.78% |
| 16+8, 256 B | 7.253 | 2.461 | −66.07% |
| 16+8, 8 KiB | 55.130 | 51.022 | −7.45% |
| 1,016+8, 64 B | 62.838 | 58.413 | −7.04% |
| 16+8, 1 MiB | 6503.938 | 6499.724 | −0.06% |
| 8,190+4 cold, 64 B | 865.844 | 866.442 | +0.07% |
| 16,378+8 cold, 64 B | 1886.994 | 1886.893 | −0.01% |

| Recovery, separate executables | Baseline µs | Candidate µs | Elapsed change |
| --- | ---: | ---: | ---: |
| `no_std` 10+4, 64 B | 6.043 | 0.815 | −86.51% |
| `no_std` 16+8, 64 B | 6.511 | 1.549 | −76.20% |
| `no_std` 16,378+8 cold, 64 B | 1964.222 | 1939.440 | −1.26% |
| `std` 16+8, 1 MiB | 6656.404 | 6679.972 | +0.35% |

The paired `std` 16+8, 1 MiB control measured +2.10% elapsed
and +0.93% thread CPU time.
