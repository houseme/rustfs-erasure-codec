# Sparse GF16 locator for std recovery

The original implementation shared the sparse locator between `no_std` and std
for work sizes up to 256 with at most 16 erased or padded positions. The current
selector allows up to 4,096 table lookups with the same 16-term limit. Parity
padding counts toward the budget. Patterns that exceed either limit use a Walsh transform. The current fallback
uses the layout width for up to 8,192 positions and the full field for wider layouts. The existing 16-entry plan
cache, its key, ownership and publication behavior are unchanged; no public API
or shard format changes.

Both `0` and `65535` represent zero modulo 65,535. For present shards the sparse
plan uses `65535` so input scaling can use direct conversion; for missing shards
it uses `0` so inverse output scaling selects the direct path. Tests compare the
locator with the full-transform oracle modulo 65,535 and cover both zero
representations in end-to-end recovery.

The std plan builder fills its array in place and calls an out-of-line sparse
helper. In the tested Linux x86-64 release binaries, an earlier version that
returned the array added a roughly 128 KiB helper stack frame. The in-place
version removed that frame; its caller's frame was comparable to the original
full-transform builder. These observations are compiler- and target-specific,
not a portable stack size guarantee. The shared helper is also used by `no_std`.

## Performance

The [std benchmark](../benchmarks/gf16-std-sparse-locator/2026-11-01/std-fwht-probe.rs)
uses 32 distinct erasure masks for its cold case, exceeding the 16-entry LRU,
and one repeated mask for its warm case. Cold means a plan-cache miss: codec
construction, global tables and fixtures are already initialized. Recovered bytes
are checked before and after timing. Both sides were compiled at the same path
with Rust stable, locked dependencies, std and `simd-accel`, using one worker on
a Linux x86-64 VM. A1/B1/B2/A2 phases used 20 Criterion samples, 0.5-second
warmup and two seconds requested measurement; focused follow-ups used 40 samples,
one-second warmup and five seconds requested measurement. The guest CPU
partition and shared lease were restored. Physical-host isolation was not
verified. Drift was recorded without gating runs. Changes compare the mean of
candidate phases with the mean of baseline phases; negative means faster.

| Backend and case | Shard size | Measured change |
| --- | ---: | ---: |
| GFNI, plan-cache miss, three cases | 64 B | −96.88% to −95.80% |
| GFNI, plan-cache miss, three cases | 1 MiB | −6.63% to −2.44% |
| GFNI, warm plan, three cases | 64 B | −3.68% to −0.95% |
| GFNI, warm plan, three cases | 1 MiB | +1.03% to +1.77% |
| AVX2 without GFNI, plan-cache miss, three cases | 64 B | −97.08% to −96.27% |
| AVX2 without GFNI, plan-cache miss, three cases | 1 MiB | −13.34% to −4.52% |
| AVX2 without GFNI, warm plan, three cases | 64 B | −5.70% to −1.75% |
| AVX2 without GFNI, warm plan, three cases | 1 MiB | −4.55% to −0.32% |

For example, GFNI 10+4 with four missing 64-byte shards changed from 251.90 µs
to 7.86 µs. A longer four-missing warm follow-up measured −3.22% and −2.99%
at 64 B, and +0.36% and −0.21% at 1 MiB. The initial GFNI 10+4 1 MiB cold
and warm baseline drift was −4.00% and −4.50%, respectively. These observations
are specific to the tested VM and workload. Backend names refer to the selected
GF8 backend; that selection controls eligibility for GF16 GFNI butterflies.
Other GF16 operations still dispatch independently by CPU capability.

The longer [pure encoding control](../benchmarks/gf16-std-sparse-locator/2026-11-01/encode-only-probe.rs)
measured +2.32% and +3.07% at 64 B, and −0.19% and −0.36% at 1 MiB. The mixed
screen measured −0.01% and −1.53% for 64 B encoding; thus the small encoding
change is sensitive to measurement conditions and a regression cannot be ruled
out. An A/A control on the earlier baseline binaries gave +0.42% and +0.13% at
64 B. These are not guarantees for other hosts.

The in-place refactor also changes the shared `no_std` helper. Its x86 AVX2
benchmark `.text` was not byte-identical to the prior version, so a separate
12-case recovery comparison was run with the same 20-sample phase settings.
Changes ranged from −2.67% to +2.81% over 64 B, 4 KiB and 1 MiB. The
+2.81% result was 16+8 with one missing 4 KiB shard and +0.40% baseline drift;
one 64 B baseline drift was −8.75%. These measurements cannot establish that
the refactor has no small regressions.
The measurements are retained as `inplace_nostd_avx2` in the raw data.

The [threshold probe](../benchmarks/gf16-std-sparse-locator/2026-11-01/threshold-probe.rs)
cycles 32 masks. At the 256-work-size/16-term boundary, 64 B and 4 KiB
cache-miss recovery improved 74.45% and 47.59%; the 48-work-size/16-term cases
improved 93.29% and 82.89%. The 17-term and 257-work-size fallback cases
ranged from −1.44% to +0.70%. The final in-place runs are retained as
`inplace_threshold`.

The [x86 stage estimates](../benchmarks/gf16-std-sparse-locator/2026-11-01/x86-estimates.json)
retain the in-place results under `inplace_*` and earlier experiments under their
own names. The `inplace_avx2` and `inplace_threshold` entries contain the final
AVX2-only and threshold runs, respectively. The separate
[AArch64 screen](../benchmarks/gf16-std-sparse-locator/2026-11-01/aarch64-screen.json)
measured the earlier returned-array prototype without isolation and is
exploratory only.

## Correctness and compatibility

Tests cover the full-transform oracle, boundary cases, present/missing zero
representations, concurrent same- and distinct-pattern cache access, and reuse
across parallel decode chunks. The all-feature workspace suite excluding the
fuzz package and all-target, all-feature Clippy passed on AArch64 for the in-place implementation; targeted
diagnostic source-binding tests passed after regenerating their expected hashes.

The [std cross-version probe](../benchmarks/gf16-std-sparse-locator/2026-11-01/)
shares the 1,708-pattern corpus with the `no_std` probe, including selective
recovery and rejected buffer checks. The in-place implementation passed it on
AArch64 with `scalar-rust` and `rust-neon` backends, and in `no_std` on AArch64
and WASM, and on Linux x86 with AVX2 and with SSSE3 but AVX disabled.
The std probe also passed on Linux x86 with `scalar-rust`,
`rust-avx2` and `rust-gfni-avx2` selected for GF8. In particular, selecting
`scalar-rust` does not force all GF16 operations to scalar code. Linux x86 passed
456 all-feature library tests and 413 std-only library tests, with five ignored
in each run.

An unpublished crate archive for commit `395c498` contained 66 Rust source files
matching the checkout byte for byte. The extracted archive passed the same
1,708-pattern probe on AArch64 in std with `rust-neon`, and in `no_std` on
AArch64 and WASM.

The shared [cross-version fuzz target](../benchmarks/gf16-nostd-sparse-locator/2026-11-01/fuzz/)
supports `--features std-simd` in addition to its default `no_std` mode. Bounded
AddressSanitizer runs of the in-place implementation completed 10,901 std and
19,109 `no_std` iterations without a crash. These are bounded tests, not
exhaustive proof.

Run the std interoperability probe with:

```sh
CARGO_TARGET_DIR=target/std-sparse-compat RUSTUP_TOOLCHAIN=stable \
  cargo run --offline --locked --release --features simd-accel \
  --manifest-path benchmarks/gf16-std-sparse-locator/2026-11-01/Cargo.toml
```

The benchmark sources and raw stage estimates are retained alongside the probe.
The fuzz command in the `no_std` evaluation can be reused with
`--features std-simd` before the target name to exercise std instead.

## Wider layouts within the lookup budget

The selector multiplies the number of active work positions by the number of
erased and padded positions. The direct path evaluates up to 16 terms with
at most 4,096 lookups. The inline locator capacity stays at 256 entries.
The full transform still handles larger products or denser erasure patterns.

A local macOS ARM64 release comparison with `simd-accel` and one worker used
`fc59b0ae` as the baseline. Cold cases cycle 64 distinct masks to exceed the
16-entry plan cache. The warm case repeats one mask. Each process warmed for
0.8 seconds and measured for at least 1.4 seconds. Both sides of each ABBA row
stayed within 5% drift, and recovered bytes were checked before and after timing.
The table reports mean time per recovery in microseconds.

| Work positions | Data+parity | Bytes per shard | Case | A1 | B1 | B2 | A2 | Mean change |
|---:|---:|---:|---|---:|---:|---:|---:|---:|
| 512 | 508+4 | 64 | Cold, mixed | 270.129 | 130.354 | 129.538 | 271.098 | −52.0% |
| 1,024 | 1020+4 | 64 | Cold, mixed | 428.348 | 288.187 | 287.688 | 425.974 | −32.6% |
| 2,048 | 2044+3 | 64 | Cold, one missing data shard plus one padded position | 545.439 | 397.543 | 395.071 | 535.670 | −26.7% |
| 4,096 | 4092+4 | 64 | Cold, one missing data shard | 998.355 | 854.624 | 850.018 | 995.884 | −14.5% |
| 4,097 | 4093+4 | 64 | Cold, full-transform control | 1260.173 | 1265.881 | 1267.083 | 1254.441 | +0.7% |
| 512 | 508+4 | 64 | Warm, mixed | 131.228 | 126.196 | 128.379 | 125.332 | −0.8% |
| 512 | 508+4 | 4,096 | Cold, mixed | 1331.950 | 1193.950 | 1195.100 | 1348.189 | −10.9% |

The wider boundary cases also compare locator coefficients with the full transform
modulo 65,535. Selective recovery tests cover both data and parity output while
leaving the other erased shard unfilled.

## Walsh transforms sized to the layout

The transform path uses the next power-of-two layout width `n` through 8,192
positions. Erasure positions and the locator indices consumed by recovery are
below `n`, so their XOR indexes the same prefix of the log table.
An `n`-point Walsh transform squared multiplies by `n`. Scaling by
`2^16 / n` gives its inverse modulo 65,535. The implementation applies the
scaling as a 16-bit rotation. The std plan still retains only the locators
needed by recovery, and `no_std` uses the unused tail of its locator buffer
for transform scratch. Wider layouts use the full-field transform and
patterns within the sparse budget use direct evaluation.

A local macOS ARM64 release comparison with `simd-accel` and one worker used
`c91d2f33` as the baseline. Each process warmed for 0.8 seconds and measured
for at least 1.4 seconds. Cold cases cycle 64 masks to exceed the 16-entry
plan cache. The warm case repeats one mask. Each mask erases at least one data
shard and one parity shard, and requests only the first erased data shard.
Recovered bytes were checked before and after every round. Both sides of each
reported ABBA row stayed within 5% drift. The 16,384-point control was rerun
because the first candidate pair exceeded the drift limit. Times are mean
microseconds per recovery.

| Layout width | Data+parity | Bytes per shard | Erasures and case | A1 | B1 | B2 | A2 | Mean change |
|---:|---:|---:|---|---:|---:|---:|---:|---:|
| 512 | 480+32 | 64 | 17, cold | 272.390 | 133.997 | 136.487 | 275.147 | −50.60% |
| 4,096 | 4064+32 | 64 | 17, cold | 1025.343 | 890.069 | 898.246 | 1017.225 | −12.45% |
| 8,192 | 4093+4 | 64 | 2, cold | 1294.974 | 1200.048 | 1201.362 | 1316.421 | −8.04% |
| 16,384 | 8190+4 | 64 | 2, full-field control | 2501.167 | 2520.131 | 2515.012 | 2510.033 | +0.48% |
| 512 | 480+32 | 64 | 17, warm | 126.940 | 127.211 | 129.637 | 127.213 | +1.06% |
| 512 | 508+4 | 64 | 2, sparse control | 133.900 | 131.839 | 132.603 | 132.679 | −0.80% |
| 512 | 480+32 | 4,096 | 17, cold | 1028.932 | 849.673 | 849.003 | 1000.423 | −16.29% |

Coefficient tests compare against the full-field transform modulo 65,535.
End-to-end tests verify both selective and full reconstruction with mixed erasures.

## 宽布局的稀疏缓存键

`std` 下，分片总数超过 256 且擦除数不超过 8 时，缓存键复用恢复本来就需要的有序擦除下标。
数据和校验下标分别参与哈希和比较。最多 256 个分片的布局保留存在掩码，擦除较多的宽布局使用位图。
热查询借用对应的表示，哈希在锁外完成。只有缺失的计划才构造拥有型键。
在途合并、LRU 以及缓存和在途登记的字节上限仍按实际存储计费。

下表为本机 macOS ARM64、release、`simd-accel`、单工作线程与 `84dde21b` 的对照。
每分片 64 字节，只请求首个缺失的数据分片。热用例重复一个掩码，冷用例循环 64 个掩码以超过 16 项计划缓存。
分配列为一次恢复从分配器申请的累计次数和字节。各版本的两轮请求数据一致。

| 布局宽度 | 数据+校验 | 场景 | 分配次数 | 申请字节 |
|---:|---:|---|---:|---:|
| 1,024 | 1020+4 | 热，2 个擦除 | 3 → 3 | 17472 → 17472 |
| 16,384 | 16376+8 | 热，2 个擦除 | 3 → 3 | 278592 → 278592 |
| 4,096 | 4092+4 | 冷，2 个擦除 | 35 → 33 | 258568 → 250376 |
| 8,192 | 8188+4 | 冷，2 个擦除 | 48 → 46 | 614824 → 598440 |
| 16,384 | 16376+8 | 冷，2 个擦除 | 41 → 39 | 1032712 → 999944 |
| 1,024 | 992+32 | 冷，17 个擦除 | 29 → 29 | 65032 → 65032 |
| 32 | 24+8 | 热，2 个擦除 | 1 → 1 | 64 → 64 |

16,384 宽度的冷用例少申请两个完整掩码，共 32 KiB。
复测的 1,024 宽度热用例通过 5% 漂移门槛，A1–B1–B2–A2 分别为 303.467、304.235、297.708、301.910 µs，平均耗时变化为 −0.57%。
16,384 宽度冷用例和 1,024 宽度密集对照的复测漂移超限，表中只使用其可重复的分配数据。

## 宽布局的密集缓存键位图

分片总数超过 256 且擦除超过 8 个时，缓存键现在按每个分片一位记录完整擦除集合。
用解码已经需要的下标列表在栈上构建检索位图。哈希和碰撞比较使用位图与分片计数。
计划缓存和在途登记仍按实际拥有的存储计费。查询暂存最多使用 8 KiB 栈空间，
热命中只借用位图。小布局的存在掩码和宽稀疏键继续适用。

本机 macOS ARM64、release、`simd-accel`、单工作线程，与 `2ecf77fd` 对照。
每分片 64 字节，只恢复首个请求的数据分片。热用例重复一个擦除模式，冷用例循环 64 个模式。
分配列记录一次恢复的累计堆请求。各版本两个进程记录的请求数据一致。

| 布局宽度 | 数据+校验 | 场景 | 分配次数 | 申请字节 |
|---:|---:|---|---:|---:|
| 1,024 | 992+32 | 热，17 个擦除 | 3 → 3 | 17472 → 17472 |
| 1,024 | 992+32 | 冷，17 个擦除 | 29 → 29 | 65032 → 63240 |
| 4,096 | 4064+32 | 冷，17 个擦除 | 35 → 35 | 258568 → 251400 |
| 16,384 | 16352+32 | 热，17 个擦除 | 3 → 3 | 278592 → 278592 |
| 16,384 | 16352+32 | 冷，17 个擦除 | 41 → 41 | 1032712 → 1004040 |
| 16,384 | 16376+8 | 热，2 个擦除 | 3 → 3 | 278592 → 278592 |
| 32 | 24+8 | 热，2 个擦除 | 1 → 1 | 64 → 64 |

16,384 宽度的一个密集键由 16 KiB 掩码降至 2 KiB 位图。冷恢复中计划键与在途登记
各需一份，因此每次合计少申请 28 KiB。
首轮和复测以 5% 的两侧漂移为门槛。16,384 宽度的密集热用例在首轮各侧漂移为
2.81% 和 2.38%，耗时变化 −0.83%。32 宽度的复测耗时持平。
16,384 宽度的稀疏热对照两轮耗时变化分别为 +3.47% 与 −2.31%。
密集冷用例的计时漂移超限，表中只采用可重复的堆请求数据。

## Reusing the normalized Walsh spectrum

With `std`, each bounded transform width from 2 through 8,192 initializes its
normalized log spectrum on first use. Plans with different erasure masks
borrow the same spectrum. The shared coefficient payload is at most 32 KiB
across all widths. The std bounded builder uses one temporary locator array;
`no_std` continues to calculate the spectrum in the locator buffer tail.

This macOS ARM64 comparison uses release, `simd-accel`, and one worker against
`4030a7c3`. Each process warms the field and width for 0.8 seconds, then samples
for at least 1.4 seconds. Cold recovery cycles 64 erasure masks to exceed
the plan cache. Each mask requests one erased data shard. The table reports
A1–B1–B2–A2 mean microseconds per recovery with both sides within 5% drift.

| Width | Data+parity | Bytes per shard | Erasures and case | A1 | B1 | B2 | A2 | Mean change |
|---:|---:|---:|---|---:|---:|---:|---:|---:|
| 8,192 | 4093+4 | 64 | 2, cold | 1212.498 | 1175.871 | 1187.251 | 1180.501 | −1.25% |
| 4,096 | 4064+32 | 64 | 17, cold | 921.095 | 908.552 | 903.701 | 891.661 | −0.03% |
| 512 | 480+32 | 64 | 17, cold | 138.604 | 137.365 | 135.511 | 135.655 | −0.50% |
| 512 | 480+32 | 4,096 | 17, cold | 885.269 | 886.282 | 873.099 | 881.785 | −0.43% |
| 16,384 | 8190+4 | 64 | 2, full-field control | 2522.894 | 2510.361 | 2528.539 | 2629.675 | −2.21% |
| 512 | 480+32 | 64 | 17, warm plan | 131.435 | 130.854 | 130.751 | 131.351 | −0.45% |
| 512 | 508+4 | 64 | 2, sparse control | 133.158 | 132.623 | 132.926 | 133.953 | −0.58% |

A separate release probe calls the existing plan builder directly through a
temporary adapter. It cycles the same erasure patterns and warms the width
before sampling. This measures plan construction with mask preparation,
excluding cache lookup and shard transforms. Each process warms for 0.7 seconds
and samples for at least 1.4 seconds. Both sides stayed within 5% drift. Times
are mean microseconds per plan.

| Width | A1 | B1 | B2 | A2 | Mean change |
|---:|---:|---:|---:|---:|---:|
| 512 | 4.025 | 3.180 | 3.171 | 4.037 | −21.22% |
| 4,096 | 27.073 | 19.994 | 19.950 | 26.929 | −26.03% |
| 8,192 | 51.095 | 35.408 | 35.390 | 49.859 | −29.87% |
