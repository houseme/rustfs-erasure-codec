# rustfs-erasure-codec

[![CI](https://github.com/houseme/rustfs-erasure-codec/actions/workflows/ci.yml/badge.svg)](https://github.com/houseme/rustfs-erasure-codec/actions/workflows/ci.yml)
[![Crates](https://img.shields.io/crates/v/rustfs-erasure-codec.svg)](https://crates.io/crates/rustfs-erasure-codec)
[![Documentation](https://docs.rs/rustfs-erasure-codec/badge.svg)](https://docs.rs/rustfs-erasure-codec)
[![dependency status](https://deps.rs/repo/github/houseme/rustfs-erasure-codec/status.svg)](https://deps.rs/repo/github/houseme/rustfs-erasure-codec)
[![Crates.io Total Downloads](https://img.shields.io/crates/d/rustfs-erasure-codec)](https://crates.io/crates/rustfs-erasure-codec)
[![Crates.io License](https://img.shields.io/crates/l/rustfs-erasure-codec)](https://crates.io/crates/rustfs-erasure-codec)

English | [Chinese](README_CN.md)

`rustfs-erasure-codec` is a Rust 2024 Reed-Solomon erasure-coding library for
memory-resident shards, targeted recovery, progressive recovery, and block-based
streaming workloads.

The current `9.2.1` line provides:

- classic Reed-Solomon over `GF(2^8)` and `GF(2^16)`
- Leopard GF8 and Leopard GF16 codec families
- runtime-dispatched SIMD backends for `galois_8`
- reusable verification and reconstruction workspaces
- targeted and progressive recovery APIs
- block streaming encode, verify, and reconstruct APIs
- `no_std` support and a WASM companion crate

Start with the [Rust quick start](#quick-start), the [Node.js and browser WASM guide](wasm/README.md), or the [validation and benchmark commands](#validation-and-benchmarks).

## Install

Default `std` build:

```toml
[dependencies]
rustfs-erasure-codec = "9.2.1"
```

Enable all supported SIMD backends:

```toml
[dependencies]
rustfs-erasure-codec = { version = "9.2.1", features = ["simd-accel"] }
```

Enable only the backend family you deploy:

```toml
[dependencies]
rustfs-erasure-codec = { version = "9.2.1", features = ["simd-neon"] }   # aarch64
# rustfs-erasure-codec = { version = "9.2.1", features = ["simd-ssse3"] } # x86_64
# rustfs-erasure-codec = { version = "9.2.1", features = ["simd-avx2"] }  # x86_64
# rustfs-erasure-codec = { version = "9.2.1", features = ["simd-avx512"] }# x86_64
# rustfs-erasure-codec = { version = "9.2.1", features = ["simd-gfni"] }  # x86_64
# rustfs-erasure-codec = { version = "9.2.1", features = ["simd-vsx"] }   # powerpc64
```

Runtime dispatch is guarded. Unsupported ISAs fall back to scalar execution.

The opt-in `experimental-small-update` feature uses inline delta scratch for
Classic incremental updates of shards up to 256 field elements when each
element occupies at most three bytes. Other updates keep the existing path.
It is disabled by default while native performance validation is pending.

```toml
rustfs-erasure-codec = { version = "9.2.1", features = ["experimental-small-update"] }
```

The default-off `experimental-matrix-inline512` feature limits inline matrix
storage to 512 field elements. This can reduce stack use for wide custom field
elements, while some wider matrices may require additional heap allocations.
It does not guarantee a particular stack limit; performance validation is
ongoing.

```toml
rustfs-erasure-codec = { version = "9.2.1", features = ["experimental-matrix-inline512"] }
```

`experimental-matrix-builder` additionally reuses the inversion workspace for
large Vandermonde matrices and enables `experimental-matrix-inline512`. The
built-in GF8/GF16 fields support this path; custom fields retain the previous
builder unless they explicitly opt in through
`Field::supports_matrix_workspace_reuse`. This feature is disabled by default
and has not passed native performance acceptance.

The opt-in `experimental-pr1-kernels` feature adds generated 6+2 encoding for
AVX2, AVX-512 and NEON builds, additional 6+3 / 8+3 / 8+4 AVX-512 shapes,
and bounded AVX2/AVX-512 table-row kernels for Classic reconstruction. Enable
a matching SIMD feature as well. Table rows are used only on serial recovery
after stable shard views are prepared; existing parallel and backend dispatch
remain in place. Native performance acceptance is still pending.

```toml
rustfs-erasure-codec = { version = "9.2.1", features = ["simd-avx2", "experimental-pr1-kernels"] }
```

`experimental-parallel-multi-output` opts into additional generated encoding
shapes and GFNI dot-product rows for parallel jobs. It requires a supported SIMD
feature and uses existing checked kernels, job limits and backend selection.
GFNI jobs retain row accumulators across inputs and handle up to four outputs.
Native throughput validation is ongoing.

## Quick Start

```rust
use rustfs_erasure_codec::galois_8::ReedSolomon;
use rustfs_erasure_codec::VerifyWorkspace;

fn main() {
    let rs = ReedSolomon::new(3, 2).unwrap();

    let mut shards = vec![
        vec![0, 1, 2, 3],
        vec![4, 5, 6, 7],
        vec![8, 9, 10, 11],
        vec![0, 0, 0, 0],
        vec![0, 0, 0, 0],
    ];

    rs.encode(&mut shards).unwrap();
    let original = shards.clone();

    let mut missing: Vec<Option<Vec<u8>>> = shards.into_iter().map(Some).collect();
    missing[0] = None;
    missing[4] = None;

    rs.reconstruct(&mut missing).unwrap();

    let rebuilt: Vec<Vec<u8>> = missing.into_iter().map(|shard| shard.unwrap()).collect();
    let mut workspace = VerifyWorkspace::new(&rs, rebuilt[0].len());

    assert!(rs.verify_with_workspace(&rebuilt, &mut workspace).unwrap());
    assert_eq!(rebuilt, original);
}
```

For repeated verification, prefer `verify_with_workspace(...)` or
`verify_with_buffer(...)` over plain `verify(...)`. With `std`, use
`verify_with_workspace_par(...)` to combine the existing parallel policy with
reusable scratch for any supported field, including tower GF16. Keep one
workspace per concurrent operation; it resizes for changed shard shapes.
For a Classic layout with one data shard and a coefficient of one in every
parity row, `verify` and `verify_par` compare each parity shard directly with
the data shard.
[Classic parity copy verification benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#compare-classic-parity-copies-directly)
The Classic 1+1 serial matrix encoder copies parity directly when its
coefficient is one and the shard has at most 16,384 elements.
[Classic parity copy encoding benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#copy-small-classic-parity-shards-directly)

Classic `verify` regenerates and compares at most 262,144 field elements per
parity shard at a time. Classic matrix `verify_par` and GF8 `verify_opt` use the
same bound when the execution policy selects one job. A mismatch stops later
stripes once all lengths have been validated. Caller-provided buffers and
workspaces still receive complete parity. Leopard verification rejects lengths
that are not multiples of 64 before resizing a workspace.

With `std`, GF8 `verify_opt` reuses private parity storage on the calling
thread for Classic matrix layouts with multiple data shards, up to 32 total
shards and more than 16 KiB per shard. It can retain up to 4 MiB of parity
bytes per thread, plus vector metadata. Fast XOR and Leopard keep their
existing paths. For eligible parallel shards of at least 512 KiB it checks
the first 16 KiB serially and schedules only the remaining data. Use
`verify_par` for transient storage or an explicit workspace for lifetime control.

`CodecOptions::builder().min_parallel_verify_shard_bytes(bytes)` can raise
the Classic matrix verification threshold independently of encoding and
recovery. Zero inherits the general threshold. Use
`verify_parallel_policy(shard_len)` to inspect the decision, passing a
length in field elements. See the [native verification controls](docs/verify-opt-controls.md).

Classic matrix `update` skips unchanged chunks and trims equal 256-element
blocks at both ends of changed chunks. One isolated edit therefore needs at
most 256 elements of delta storage. See the [benchmark and stress commands](docs/benchmark-methodology.md#classic-operations-and-concurrent-stress).

`verify_with_workspace` validates the supplied shards before preparing and
using the parity buffers. `verify_with_workspace_par` also uses the prepared
buffers directly for Classic single-parity XOR verification.
[Workspace verification benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-validated-workspace-buffers)
In release builds, a workspace with matching parity count and shard length
checks its prepared shape in constant time.
[Workspace shape benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#check-prepared-workspace-shape-in-constant-time)
Parallel Classic workspace verification dispatches after validating
the input and preparing the parity buffers.
[Parallel workspace validation benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-validated-inputs-in-parallel-workspace-verification)
Serial and parallel verification workspaces reuse the first validated
shard length when preparing parity scratch.
[Workspace input validation benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-shard-lengths-when-preparing-verify-workspaces)

Leopard `verify` uses one contiguous parity scratch buffer. For a single
64-byte parity shard or multiple parity shards totaling at most 1 KiB,
the parity buffer lives on the stack. The same storage
policy applies to `verify_par` when it uses the whole-shard Leopard GF8
or single-parity GF16 path.
[Leopard verification allocation benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#reduce-leopard-verify-scratch-allocations)
[Leopard small multi-parity benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#use-stack-scratch-for-small-leopard-multi-parity-verification)

For Leopard GF16 multi-parity layouts, the parallel verify APIs reuse the
parallel encoder and its job limits. `verify_par` uses one contiguous
parity scratch buffer.
[GF16 parallel verification benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#parallelize-gf16-multi-parity-verification)
For multi-parity shards of at least 1 MiB, the same parallel APIs can compare
parity shards concurrently after regeneration, within the codec's job limits.
[GF16 parallel parity comparison benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#compare-large-gf16-parity-shards-in-parallel)
For eligible GF16 multi-parity shards of at least 2 MiB, `verify_par` reuses
scratch for one 1 MiB stripe at a time when the configured parallel policy
fits each stripe.
[GF16 bounded verify scratch benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#bound-gf16-parallel-verify-scratch-by-striping)
After a parity mismatch, striped verification validates the remaining
byte views and skips regenerating their parity.
[GF16 corrupted-shard verification benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#skip-later-gf16-fft-work-after-a-parity-mismatch)

For Leopard GF16 with one parity shard, up to 32 data shards, and shard
lengths of at least 4 MiB aligned to 64 bytes, `verify_par` uses a reusable
256 KiB stripe.
[GF16 single-parity verification benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#bound-gf16-single-parity-verify-scratch)

For repeated `Option<Vec<u8>>` recovery with a stable missing pattern, prepare a
workspace once:

```rust
use rustfs_erasure_codec::galois_8::ReedSolomon;

let rs = ReedSolomon::new(10, 4).unwrap();
let mut shards = vec![vec![0u8; 1024]; 14];
rs.encode(&mut shards).unwrap();

let mut missing: Vec<Option<Vec<u8>>> = shards.into_iter().map(Some).collect();
missing[0] = None;
missing[10] = None;

let workspace = rs.prepare_reconstruct_opt_workspace(&missing).unwrap();
rs.reconstruct_opt_with_workspace(&mut missing, &workspace).unwrap();
```

The generic full-recovery path also supports tower GF16, caller-owned
`ShardSlot` buffers, and `no_std`:

```rust
use rustfs_erasure_codec::{galois_16::ReedSolomon, ShardSlot};
let rs = ReedSolomon::new(4, 2).unwrap();
let mut shards = vec![vec![[3u8, 7]; 65]; 6];
rs.encode(&mut shards).unwrap();
let mut slots: Vec<_> = shards.into_iter().map(ShardSlot::new_present).collect();
slots[0].mark_missing();
let workspace = rs.prepare_reconstruct_workspace(&slots).unwrap();
for _ in 0..3 {
    slots[0].mark_missing();
    rs.reconstruct_with_workspace(&mut slots, &workspace).unwrap();
}
```

`ReconstructWorkspace<F>` retains the format and any required inverse
independently of the codec cache. Reuse requires matching counts, effective matrix, missing pattern
and length, checked before every execution. Prepare it again when the layout
changes. It owns no payload buffers; `ShardSlot` retains those separately. The
existing GF8 `OptionVecReconstructWorkspace` name is an alias, and its option-vector
entry point keeps the bulk executor. Choose `prepare_reconstruct_data_workspace`
for data-only recovery or `prepare_reconstruct_some_workspace` for a data-only or
complete required mask. The workspace owns its requested targets and composed
parity rows; later mask changes do not alter the plan. `data_targets()` and
`parity_targets()` show its sorted outputs. The shared executor restores only
those targets while still validating all erasures. Leopard remains unsupported.

## Main APIs

With `std`, `reconstruct_with_workspace_par(...)` reuses a Classic plan and
parallelizes chunks within each target, preserving fallible target initialization
order. Field elements require `Send + Sync`; shard containers stay on the calling
thread. GF8 `Option<Vec<u8>>` callers can use
`reconstruct_opt_with_workspace_par(...)` for the bulk parallel executor. Each
concurrent call supplies its own destination buffers and may share an immutable plan.

| Area | APIs |
|---|---|
| Classic coding | `galois_8::ReedSolomon`, `galois_16::ReedSolomon` |
| Codec selection | `CodecOptions`, `CodecFamily`, `MatrixMode`, `LeopardMode` |
| Verification reuse | `VerifyWorkspace`, `verify_with_workspace`, `verify_with_workspace_par`, `verify_with_buffer` |
| Reconstruction reuse | `ReconstructWorkspace<F>`, `prepare_reconstruct_workspace`, `reconstruct_with_workspace`, `OptionVecReconstructWorkspace`, `ShardSlot<T>` |
| Targeted recovery | `reconstruct_some`, `reconstruct_some_opt` |
| Progressive recovery | `decode_idx` |
| Incremental encoding | `ShardByShard`, `encode_idx` |
| Payload helpers | `split`, `join`, `join_to_writer`, `shard_size_multiple` |
| Streaming | `encode_stream`, `verify_stream`, `reconstruct_stream`, `reconstruct_stream_from`, `reconstruct_data_stream_from`, `split_stream`, `join_stream` |

## Codec Families

`CodecOptions::codec_family` selects the algorithm family.

| Family | Status | Notes |
|---|---|---|
| `Classic` | fully supported | Default family. Supports matrix modes, `update`, `encode_single*`, `decode_idx`, and `reconstruct_some`. |
| `LeopardGF8` | supported on `galois_8` | FFT-based GF(2^8). Requires 64-byte-aligned shard lengths and supports up to 256 total shards. Classic-only APIs are rejected. |
| `LeopardGF16` | supported for high shard counts | FFT-based GF(2^16). Intended for larger total shard counts. Classic-only APIs are rejected. |

Example:

```rust
use rustfs_erasure_codec::galois_8::ReedSolomon;
use rustfs_erasure_codec::{CodecFamily, CodecOptions};

let rs = ReedSolomon::with_options(
    32,
    16,
    CodecOptions::builder()
        .codec_family(CodecFamily::LeopardGF8)
        .build(),
)
.unwrap();
```

Leopard-family constraints:

- shard lengths must be multiples of 64 bytes
- all shard buffers must have the same length
- `decode_idx(...)`, `update(...)`, and `encode_single*` remain Classic-only

The Leopard GF16 encoder checks each radix-4 block once and processes its four
work slices together. The decoder likewise checks each complete radix-4 block
before processing its active lane prefixes.
[GF16 encoder benchmarks](docs/gf16-encoder-radix4-2026-12-07.md) ·
[GF16 decoder benchmarks](docs/gf16-decoder-radix4-2026-12-07.md)

The final radix-2 FFT stage reads coefficients from the shared table in both
`std` and `no_std` builds. When FFT pruning selects one output lane, this
stage visits its pair directly.
The radix-4 plan entries use 32-bit lane indexes. The encoder stores its
inverse radix-4 blocks for all data groups in one pre-sized buffer. The
decoder pre-sizes its inverse schedule and reserves the forward schedule
at FFT widths of 64 lanes and above. For those widths, single-output pruning
locates the radix-4 block at each stage directly. When pruning selects multiple
outputs, the decoder follows marked radix-4 blocks and the corresponding
pairs in the final radix-2 stage.
[GF16 FFT plan measurements](docs/gf16-fft-final-pairs-2026-12-07.md)

With one GF16 parity shard, encoding and recovery use direct bytewise XOR
in 64 KiB chunks. Recovery XORs the surviving shards to reconstruct the
missing data or parity shard.
The shared XOR kernel accumulates 64- and 128-byte outputs locally and
stores each completed block once. On AArch64 it also handles 256-byte
outputs this way.
[GF16 256-byte encoding and recovery benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#256-byte-xor-on-aarch64-and-x86_64) ·
[GF16 fixed 128-byte XOR benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#fixed-128-byte-xor-accumulation)
For other output sizes, each chunk can combine the first four input shards
in its initial store. Later passes accumulate up to four inputs on x86_64
and AArch64, and up to three on other targets. For outputs of at most 4 KiB,
the four-input path can fold a lone trailing input into the initial store.
For larger outputs, it can fold the input into the first write of each chunk
with an exact iterator count, or an upper-bound hint on x86_64 `no_std`.
[GF16 larger-output tail folding benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#folding-a-trailing-input-into-larger-outputs) ·
With exactly six or seven inputs, the chunked kernel can write these short
outputs in one pass on x86_64 and AArch64. For eight inputs, this path
covers 4–16 KiB outputs on AArch64 and 4–64 KiB on x86_64. The x86_64
`std` path requires an exact iterator count for seven or eight inputs. For
eight-data, single-parity recovery with shards of at least 8 KiB, the
x86_64 `std` decoder passes the validated survivors with their exact count.
The x86_64 `std` AVX2 and AVX-512 paths handle eight-input outputs larger
than 64 KiB in 64 KiB tiles. For sixteen inputs and an exact iterator count,
these SIMD paths use two eight-input batches per tile from 16 KiB. Recovery
follows the configured parallel policy.
[GF16 x86_64 sixteen-input and AVX2 benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#sixteen-input-simd-batches-and-avx2-dispatch) ·
[GF16 x86_64 tiled XOR benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#tiled-eight-input-xor-on-x86_64) ·
[GF16 x86_64 eight-input recovery benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#exact-count-for-eight-input-recovery) ·
[GF16 larger eight-input XOR benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#larger-eight-input-xor-outputs) ·
[GF16 six- and seven-input XOR benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#one-pass-xor-for-six-or-seven-inputs) ·
[GF16 short five-input XOR benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#five-input-initial-xor-for-short-outputs) ·
[GF16 AArch64 four-input benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#four-input-xor-on-aarch64)
For 128-byte through 4032-byte shards with two or three data shards,
encoding and single-shard recovery write the XOR directly to their
respective destinations in one pass.
[GF16 short single-shard recovery benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#direct-recovery-for-two-or-three-inputs) ·
[GF16 short two- and three-input encoding benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#direct-encoding-for-two-or-three-inputs) ·
[GF16 x86_64 four-input XOR benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#four-input-xor-on-x86_64) ·
On x86_64 with `std`, SIMD dispatch starts at 256 bytes when the layout
has at least four inputs and at 4 KiB for any layout. The dispatch prefers
AVX-512F with AVX-512BW, followed by AVX2 and the portable loop.
[GF16 short-output SIMD benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#x86_64-simd-for-short-single-parity-outputs) ·
[GF16 x86_64 AVX-512 benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#avx-512-single-parity-xor-on-x86_64) ·
[GF16 x86_64 AVX2 benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#avx2-single-parity-xor-on-x86_64) ·
[GF16 cross-platform XOR benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#fused-initial-xor-on-linux-and-macos) ·
[GF16 single-parity encoding](docs/gf16-fft-final-pairs-2026-12-07.md#direct-single-parity-encoding) ·
[GF16 single-parity recovery](docs/gf16-fft-final-pairs-2026-12-07.md#direct-single-parity-recovery) ·
[GF16 single-parity tail benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#balance-gf16-single-parity-tail-jobs)

For 16+1 recovery with shards larger than 64 KiB and smaller than 128 KiB,
the two parallel XOR jobs are divided on 16 KiB boundaries.
With `std`, `encode_par` and `encode_sep_par` also use this scheduler
for single-parity GF16 encoding, honoring the codec's job limits and minimum
shard and job sizes.
[GF16 parallel single-parity encoding benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#parallelize-gf16-single-parity-encoding)
On AArch64, a 64 KiB parallel XOR job with eight inputs uses the
eight-input kernel on four 16 KiB tiles.
[GF16 parallel XOR tile benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#tile-eight-input-parallel-xor-on-aarch64)
On x86_64, 8+1 GF16 shards larger than 64 KiB and at most 80 KiB
use two nearly equal parallel XOR ranges on 64-byte boundaries.
[GF16 x86_64 short-tail benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#balance-eight-input-xor-tail-jobs-on-x86_64)

With `std`, `encode_par` and `encode_sep_par` also split eligible
GF16 multi-parity layouts into 64 KiB FFT chunks. This path covers up
to 64 data shards and 2–16 parity shards, and defaults to a 256 KiB
minimum shard size. Each job writes its own output ranges.
[GF16 parallel FFT encoding benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#parallelize-multi-parity-gf16-encoding)
When the full blocks divide evenly across the available jobs, the last
job processes its share of full blocks together with the short tail.
[GF16 FFT tail balancing benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#balance-parallel-gf16-fft-encoding-with-short-tails)

With all data shards available and at least twice as many data shards as parity
shards, recovery reuses the Leopard encoder. Multi-chunk recovery follows the
codec's parallel job limits and minimum sizes. For one destination, the
scheduler hands disjoint output slices directly to Rayon, including when a
minimum job size is configured. With multiple destinations, one buffer
holds the output slices for all jobs. The scheduler stores up to four
job ranges and thirty-two output slices inline, reserving space for the
groups it will create. Four jobs with eight destinations fit those buffers.
[Leopard eight-output view benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#inline-parallel-views-for-eight-leopard-outputs)

The generic recovery path stages requested destinations in one buffer and
publishes them in shard order after decoding.
With `std`, the generic path reuses one staging allocation of up to 128 KiB
per calling thread.
[Leopard staging cache benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-leopard-recovery-staging-on-the-calling-thread) ·
[Leopard staging buffer benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#one-staging-buffer-for-generic-leopard-recovery) ·
[Leopard recovery group sizing benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#reserve-storage-for-actual-recovery-groups) ·
[Leopard inline job storage benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#inline-job-storage-for-multiple-destinations) ·
[Leopard multi-destination benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#shared-slice-storage-for-multiple-destinations) ·
[Leopard parallel recovery benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#single-destination-recovery-with-a-job-size-minimum)
Selective recovery writes only
the requested missing parity shards. GF16 recovery can build a sparse error
locator for wider layouts with up to 16 erased or padded positions and at most
4,096 table lookups. Other GF16 cold recovery plans use a layout-sized Walsh
transform for widths up to 8,192 positions. With `std`, plans of the same width
share a lazily initialized log spectrum. When a wider layout needs a full-field
locator, little-endian AArch64 uses NEON for both Walsh transforms,
including their first radix-4 stages, and vectorized 32-bit modular reduction
for the locator products in `std` and `no_std` builds.
[GF16 transform measurements](docs/gf16-truncated-fwht-evaluation-2026-11-01.md#interleaved-neon-for-the-first-radix-4-stage)

In `no_std` builds, sparse recovery plans store up to 256 locator values inline.
The bounded Walsh transform shares its locator buffer with spectrum scratch.
[GF16 locator storage benchmarks](docs/gf16-nostd-scratch-2026-11-01.md#compact-locator-storage)

On AArch64, GF16 recovery batches the formal derivative XOR across complete
workspace lanes in both `std` and `no_std` builds. With `std`, it also clears
the unused IFFT input suffix once per chunk and zeros complete padding lanes
together.
On little-endian AArch64, GF16 uses the fused recovery conversion path and
can cache a 64-lane workspace with full 64 KiB chunks.
The NEON nibble tables expand four basis products for each nibble position
using vector XOR and store the low and high byte tables with one vector
store each. The basis logarithms are cached during initialization.
AArch64 GF16 butterflies update both lanes in one pass. Within a radix-4
block the two butterflies with equal coefficients share one lookup table.
With 64-byte work lanes, the pair also shares a single load of the table
into NEON registers. During GF16 recovery, work lanes of at least 8 KiB
use one NEON pass per radix-4 block, keeping both byte planes in registers
across the two butterfly layers.
[GF16 butterfly benchmarks](docs/gf16-neon-butterfly-2026-12-07.md) ·
[GF16 nibble-table benchmarks](docs/gf16-neon-nibble-tables-2026-12-07.md) ·
[GF16 workspace measurements](docs/gf16-nostd-scratch-2026-11-01.md#standard-aarch64-fused-workspace) ·
[GF16 derivative benchmarks](docs/gf16-derivative-grouping-2026-12-06.md) ·
[GF16 padding benchmarks](docs/gf16-padding-clear-evaluation-2026-11-01.md#batched-padding-clear-on-aarch64)

Sparse GF16 forward FFT pruning uses a single lane index for one target and a
packed bitmap for multiple targets.
Generic Leopard recovery stages only requested missing shards and publishes
them in shard order. Both Leopard decoders bind writable views for those
requested shards.

## Matrix Modes

`CodecOptions::matrix_mode` applies to `CodecFamily::Classic`:

- `Vandermonde`
- `Cauchy`
- `JerasureLike`
- `Custom`

Use `ReedSolomon::with_par1_matrix(...)` for legacy PARv1 parity. Some
PARv1 erasure patterns produce singular decode matrices.

For compatibility with established classic payload layouts, keep
`MatrixMode::Vandermonde`.

```rust
use rustfs_erasure_codec::galois_8::ReedSolomon;
use rustfs_erasure_codec::CodecOptions;

let custom_rows = vec![vec![1u8, 1, 1], vec![1u8, 2, 4]];
let rs = ReedSolomon::with_custom_matrix(3, 2, &custom_rows, CodecOptions::default()).unwrap();
```

## Memory Reuse

`ShardSlot<T>` lets repeated reconstruct flows retain missing-shard buffers:

```rust
use rustfs_erasure_codec::galois_8::{mark_missing_slots, shards_to_slots, ReedSolomon};

let rs = ReedSolomon::new(4, 2).unwrap();
let mut shards = vec![
    vec![0, 1, 2, 3],
    vec![4, 5, 6, 7],
    vec![8, 9, 10, 11],
    vec![12, 13, 14, 15],
    vec![0, 0, 0, 0],
    vec![0, 0, 0, 0],
];
rs.encode(&mut shards).unwrap();

let mut slots = shards_to_slots(&shards);
mark_missing_slots(&mut slots, &[1, 5]);
rs.reconstruct(&mut slots).unwrap();

assert!(slots[1].is_present());
assert!(slots[5].is_present());
```

For SIMD-sensitive `galois_8` workloads, aligned shard helpers are available:

- `rustfs_erasure_codec::galois_8::alloc_aligned_shards(...)`
- `galois_8::ReedSolomon::alloc_aligned(...)`

## Encoding Format Identity

`rs.encoding_format()` exposes the resolved family, shard counts and effective
matrix used by codec equality and reconstruction workspaces. Call
`rs.encoding_format().stable_id_bytes()` to generate a versioned complete
identifier for separate metadata. Compare that identifier before reusing stored
shards; it is not inserted into shard payloads and cannot recreate a codec.
Built-in GF8 and tower GF16 define portable identities. Custom fields return
`None` unless they opt into the stable field contract. Cache, backend and thread
settings do not affect encoding identity. Serialization is explicit and stays
outside encode/reconstruct hot paths.

## Streaming

The streaming API lives under `rustfs_erasure_codec::stream` and is available
with the default `std` feature.

Main entry points:

- `stream::StreamCodec`: stateful `NewStream()`-style facade bundling codec, `StreamOptions`, and reusable `StreamWorkspace`
- `encode_stream(...)`
- `verify_stream(...)`
- `reconstruct_stream_from(...)`: independent `Option<Read>` / `Option<Write>` endpoints
- `reconstruct_data_stream_from(...)`: data-only recovery into independent writers (`data_shards` or `total_shards` slots)
- `reconstruct_stream(...)`: compatible `Cursor<Vec<u8>>` adapter
- `split_stream(...)` / `join_stream(...)`: bounded-memory stream splitting and joining

Use `StreamCodec::with_read_io_mode(...)` and `with_write_io_mode(...)` to
configure read and write scheduling independently. Large recovery blocks use
the codec's `ParallelPolicy`. `StreamCodec::with_strict_validation(true)`
requires equal-length, nonempty inputs for encoding and verification. A length
error leaves parity from previous blocks available. Default encoding zero-pads
shorter inputs.

For repeated operations, create `stream::StreamWorkspace::new()` and pass it as
the last argument to `encode_stream_with_workspace`,
`verify_stream_with_workspace`, `reconstruct_stream_from_with_workspace`,
`reconstruct_data_stream_from_with_workspace` or
`reconstruct_stream_with_workspace`. The workspace reuses buffers across calls
and recovery coefficients across compatible formats and missing patterns.
It adapts to block sizes and stream lengths, retaining high-water buffer
capacities until `clear()`. Concurrent operations each supply their own workspace.

Current scope:

- implemented on the Classic `galois_8` path
- tuned for block-based processing via `StreamOptions`
- validates endpoint layout and recoverability before I/O, then equal input lengths before writing each block
- rejects Leopard-family codecs with `UnsupportedCodecFamily`

Use `reconstruct_stream_from` for bounded-memory recovery from files or other
non-Seek streams. Both arrays contain one slot per shard: `Some(reader)` means
present and requires `None` writer; missing input is `None` with a `Some(writer)`.
At least the data-shard count must be present, including for an empty dataset.
Readers and writers start at their current positions; short I/O and interruptions
are handled. Completed output can remain after an error, and writers are not
flushed automatically. The Cursor adapter retains its older empty-Vec presence
inference and in-memory output behavior. See the [completion audit and example](docs/erasure-codec-completion-audit-2026-10-17.md).

## Runtime Backend Control

For x86-64 `no_std` builds, compiling with `-C target-feature=+avx2` enables
AVX2 acceleration for Leopard GF16 encoding and recovery, including SSSE3 layout
conversion. Such binaries require a CPU that supports AVX2.

Environment variables:

- `RSE_BACKEND_OVERRIDE`
- `RSE_STRICT_BACKEND_OVERRIDE=1`

An unset or `auto` `RSE_BACKEND_OVERRIDE` allows generated SIMD encode code when
the platform supports it. Any recognised explicit override, including `scalar`,
uses the selected generic backend and bypasses generated SIMD codegen.
Recognised explicit backend names are `scalar`, `rust-neon`, `rust-ssse3`,
`rust-avx2`, `rust-avx512`, `rust-gfni-avx2`, `rust-gfni-avx512`, and
`rust-vsx`.

Inspection helpers:

- `galois_8::active_backend_name()`
- `galois_8::active_backend_kind()`
- `galois_8::active_backend_id()`

## Tuning And Profiling

Useful `CodecOptions` knobs:

- `fast_one_parity`
- `inversion_cache`
- `inversion_cache_capacity`
- `inversion_cache_max_bytes`
- `max_parallel_jobs`
- `min_parallel_shard_bytes` / `min_bytes_per_job` / `CodecOptionsBuilder::auto_parallel_for_shard_size(...)`

On x86_64 and AArch64, Classic `fast_one_parity` uses blocked XOR
for 4–16 data shards of at least 256 KiB when the field provides
validated GF8 byte views.
[Large Classic XOR benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#block-large-classic-single-parity-xor)
Serial reconstruction also uses blocked XOR to recover one missing data or
parity shard under the same conditions.
[Classic single-parity recovery benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#use-blocked-xor-for-classic-single-parity-recovery)
Parallel reconstruction uses blocked XOR for eligible shards of at least
4 MiB. The reconstruction policy and active pool bound the number of tasks.
[Parallel Classic recovery benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#parallelize-blocked-xor-for-classic-single-parity-recovery)
In characteristic-two fields, Classic `fast_one_parity` data recovery
borrows the all-ones parity row and skips inverse construction and lookup.
[Classic single-parity planning benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-the-parity-row-in-classic-single-parity-plans)
Serial Classic GF8 single-parity recovery also uses direct field addition
for 64–256 B shards in 4–16 data-shard layouts.
[Small Classic recovery benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#use-direct-xor-for-small-classic-single-parity-recovery)
The generic serial Classic `fast_one_parity` executor borrows the
single destination separately from the two survivor ranges.
[Single-destination recovery benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#borrow-the-single-classic-recovery-destination-directly)
For characteristic-two fields, unprepared serial `reconstruct`,
`reconstruct_data`, and `reconstruct_some` can recover a requested
single erasure directly after layout validation.
[Unprepared single-parity recovery benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#recover-a-single-classic-erasure-directly-after-validation)
Classic reconstruction establishes the shard length once before scanning
the remaining present prefix.
[Classic present-prefix benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#compare-present-shard-lengths-against-one-validated-length)
Classic reconstruction workspaces compare each reused shard with its
prepared length or erasure, and validate the remaining lengths in order
if a shard differs.
[Classic workspace validation benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#match-prepared-classic-workspace-layouts-directly)
Workspaces can be reused across independently constructed codecs with the
same effective format. Format comparison checks their matrix coefficients
as one row-major slice.
[Workspace format comparison benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#compare-workspace-format-coefficients-contiguously)
When the reconstruction policy selects one job, parallel Classic workspace
calls use the same single-parity kernels as serial reconstruction.
[Classic workspace serial fallback benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-serial-kernels-in-parallel-classic-workspace-fallbacks)
Serial Classic `fast_one_parity` recovery with `Option<Vec<u8>>` also
binds its single requested destination directly.
[Classic single-destination Option recovery benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#bind-the-single-classic-option-destination-directly)
When the policy selects serial execution, Classic `fast_one_parity`
calls to `reconstruct_opt` and `reconstruct_data_opt` can recover a
missing first data shard directly after layout validation.
[Unprepared Classic Option recovery benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#recover-a-serial-classic-option-erasure-without-building-a-plan)
Serial Classic `fast_one_parity` calls to `reconstruct_opt` can initialize
a missing final parity shard of at most 256 B from the first data shard.
[Final-parity Option recovery benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#recover-a-final-classic-option-parity-shard-directly)
Serial Classic GF8 single-parity Option recovery also uses the short XOR
path when only the first data shard is missing and shards are at most
256 B. The first-data and final-parity paths share fixed-width XOR
accumulation for 64 B and 128 B shards, and for 256 B on AArch64.
[Short Option recovery benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#accelerate-short-classic-option-erasure-recovery)
When only the final parity shard is missing, serial Classic GF8
`reconstruct_opt` validates the survivors and recovers the shard without
constructing a recovery plan. Shards up to 256 B use the short XOR kernel.
[Plan-free final parity benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#skip-the-plan-for-short-classic-final-parity-recovery)
With `fast_one_parity`, the serial Classic GF8 Option APIs also use
the short XOR kernel for a single missing interior data shard and for
a single requested erasure in a validated workspace, with shards up to
256 B.
[Short planned recovery benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-short-xor-for-planned-classic-option-recovery)
With Classic GF8 `fast_one_parity`, `reconstruct_opt_with_workspace_par`
and `reconstruct_some_opt` also use short XOR for a single requested
erasure up to 256 B when its recovery stage selects serial execution.
[Serial fallback benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-short-xor-in-parallel-option-entry-points)
When the serial policy is selected for a Classic GF8 single-parity
interior erasure, the unprepared Option entries recover the missing
data shard directly after validating shard lengths.
[Interior erasure benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#skip-interior-classic-option-recovery-plans)
[Combined Classic recovery results against the previous main](docs/gf16-fft-final-pairs-2026-12-07.md#validate-combined-classic-option-recovery)
`encode_sep_par` and `encode_par` split eligible parity shards of at
least 4 MiB across two Rayon tasks when the codec policy and active pool
both allow two jobs.
[Parallel Classic XOR benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#parallelize-large-classic-single-parity-xor)
The Classic parallel verification APIs use the same path to regenerate
eligible parity before comparing it with the supplied parity shard.
[Parallel Classic verification benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#parallelize-large-classic-single-parity-verification)
For eligible Classic byte shards, ordinary `verify_par` checks the
first 16 KiB before scheduling two tasks. Each task compares the rest
in 64 KiB tiles using stack scratch. Tasks check for a reported mismatch
before starting each tile.
[Tiled Classic verification benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#verify-large-classic-xor-parity-in-tiles)
[Classic verification cancellation benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#stop-classic-xor-verification-after-a-mismatch)

Classic inverse caches have an 8 MiB default accounting budget per codec in
addition to their entry limit. `inversion_cache_max_bytes(0)` selects that default;
positive values specify a byte budget. `reconstruction_cache_memory()` reports
retained entries, charged bytes and the budget. Charges cover matrix storage and
key capacity. LRU bookkeeping, Arc counters, allocator overhead and matrices held
by external workspaces after eviction are outside this accounting. An entry that
exceeds the budget is used locally while the cache retains its existing entries.

Classic cache requests hash borrowed erasure indices before acquiring the cache
mutex. Lookups, replacements and insertion reuse that hash. Memory snapshots
read entry counts and charged bytes under the same state guard.

For Classic layouts with at least 64 data shards and one to four missing data
shards, cached inverses retain the missing coefficient rows and represent the
surviving systematic rows implicitly. `reconstruction_cache_memory()` charges
the owned coefficients and missing-row metadata. Prepared recovery plans and
progressive decoding use the same logical inverse coefficients.

Leopard GF8/GF16 encoders retain up to two layouts per calling thread within a
combined 4 MiB work-buffer budget and a separate 1 MiB plan budget per family.
GF16 decode preserves cached work across oversized calls. When a full decode
workspace exceeds the per-thread budget, a parallel job that handles only the
short tail sizes its workspace to that tail. The shared decode-plan cache has
a 16-entry limit and an 8 MiB key-and-plan accounting budget.
[GF16 tail workspace benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#size-uncached-gf16-decode-work-to-the-tail)

With `std` on x86_64, AVX2 and SSSE3 recovery paths fuse byte conversion and
multiplication. They cache eligible FFT workspaces without conversion scratch.
[GF16 x86_64 workspace benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-gf16-work-at-the-x86-cache-limit)
A cached decode allocation can serve another FFT layout when the requested
workspace is between 75% and 100% of the cached backing capacity and any
required conversion scratch fits. Both the lane count and stride can change.
[GF16 mixed-size workspace benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-gf16-work-across-nearby-chunk-lengths) ·
[GF16 cross-layout workspace benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-gf16-work-across-fft-layouts)

For GF16 FFT recovery of shards above 64 KiB and up to 96 KiB, a 48 KiB first
job leaves more work for the second job when the full workspace exceeds the
thread cache budget and the enlarged second workspace fits.
[GF16 FFT tail scheduling benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#balance-wide-gf16-fft-tail-jobs)
With 128 FFT lanes, when enlarging the second job would exceed that budget,
32 KiB chunks let the scheduler use a third worker if the configured limits
permit it.
[GF16 three-job FFT benchmarks](docs/gf16-fft-final-pairs-2026-12-07.md#use-a-third-worker-for-wide-gf16-fft-recovery)

With `std`, concurrent GF16 decode-plan misses for the same layout and erasure
mask share one in-flight build. Weak registrations are limited to 16 keys and
128 KiB of accounted key storage. When either limit is reached, new keys build
independently. Oversized plans can be shared by the current callers, with their
storage released when those callers finish using them.

For more than 256 shards with at most eight erasures, a GF16 plan key stores
only the erased data and parity indices. Wider layouts with more erasures
use a packed bitmap, and layouts of at most 256 shards use the presence mask.
Warm lookups borrow the selected representation and hash it before taking the
shared cache mutex. Bitmap construction uses stack scratch. Misses reuse that
hash for rechecks and insertion.

Parallel-policy environment variables:

- `RS_PARALLEL_POLICY_MIN_PARALLEL_SHARD_BYTES`
- `RS_PARALLEL_POLICY_MIN_BYTES_PER_JOB`
- `RS_PARALLEL_POLICY_MAX_JOBS`
- `RS_PARALLEL_POLICY_L2_CACHE_BYTES`
- `RS_PARALLEL_POLICY_DEBUG`

Optional metrics:

- `benchmark-metrics` feature
- `leopard_gf8_profile_stats()`
- `reset_leopard_gf8_profile_stats()`

## Validation And Benchmarks

Run these commands from the repository root with the current stable Rust toolchain:

```bash
cargo test --locked --workspace --exclude rustfs-erasure-codec-fuzz --features simd-accel
cargo test --locked -p rustfs-erasure-codec --no-default-features --features simd-accel
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
```

Use the same codec contract corpus as the [fuzz harness](fuzz/README.md) via
`cargo test --locked -p rustfs-erasure-codec --test codec_contract_matrix`.
The [WASM guide](wasm/README.md#maintenance) covers the Rust host tests and the
generated package in Node.js and Chromium.

Run the release-mode stress test with a reproducible seed and check that the
Criterion plan benchmark can execute every case:

```bash
RSE_STRESS_ROUNDS=128 RSE_STRESS_SEED=1234 cargo test --locked --release \
  -p rustfs-erasure-codec --features 'simd-accel benchmark-metrics' \
  --test codec_stress sustained_codec_stress -- --exact --ignored --nocapture
cargo bench --locked --bench reconstruct_plans -- --test
```

The stress test checks shared codec use, recovery bytes, and cache bounds.
Criterion's `--test` mode runs each case as a functional check. For a throughput
measurement, run `cargo bench --locked --bench galois_backend --features simd-accel`.

Backend-sensitive performance work should use the ABBA drift gate:

```bash
RSE_ABBA_BACKEND=auto \
RSE_ABBA_SAMPLE_SIZE=20 \
RSE_ABBA_WARMUP_TIME=2 \
RSE_ABBA_MEASUREMENT_TIME=2 \
bash scripts/run_galois_backend_abba.sh <baseline-ref> <candidate-ref>
```

The runner prebuilds both commits before A1. Withhold performance conclusions
if either A1/A2 or B1/B2 exceeds the drift limit. For native x86_64 and
AArch64 comparisons, follow the [GF8 instruction-set screen](docs/benchmark-methodology.md#native-gf8-instruction-set-screen).
Its raw captures can be replayed offline with `cargo xtask replay-isa`.

Useful references:

- [docs/benchmark-methodology.md](docs/benchmark-methodology.md)
- [docs/README-performance-index.md](docs/README-performance-index.md)
- [docs/ec-klauspost-feature-comparison.md](docs/ec-klauspost-feature-comparison.md)
- [scripts/README.md](scripts/README.md)

## Provenance

Versions `0.9.0` through `6.0.0` were originally created by
[Darren Ldl](https://github.com/darrenldl) and later maintained by the
[rust-rse](https://github.com/rust-rse) community.

Since `7.0.0`, the project has been maintained under
[houseme/rustfs-erasure-codec](https://github.com/houseme/rustfs-erasure-codec)
and reflects the Rust 2024 rewrite, runtime SIMD architecture, Leopard codec
families, and RustFS compatibility hardening.

## Contributing

Contributions are welcome. For backend-sensitive, benchmark-sensitive, or
codec-family work, include focused validation where possible.

## License

This project is released under the MIT License. See [LICENSE](LICENSE).
