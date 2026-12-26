# rustfs-erasure-codec

[![CI](https://github.com/houseme/rustfs-erasure-codec/actions/workflows/ci.yml/badge.svg)](https://github.com/houseme/rustfs-erasure-codec/actions/workflows/ci.yml)
[![Crates](https://img.shields.io/crates/v/rustfs-erasure-codec.svg)](https://crates.io/crates/rustfs-erasure-codec)
[![Documentation](https://docs.rs/rustfs-erasure-codec/badge.svg)](https://docs.rs/rustfs-erasure-codec)
[![dependency status](https://deps.rs/repo/github/houseme/rustfs-erasure-codec/status.svg)](https://deps.rs/repo/github/houseme/rustfs-erasure-codec)
[![Crates.io Total Downloads](https://img.shields.io/crates/d/rustfs-erasure-codec)](https://crates.io/crates/rustfs-erasure-codec)
[![Crates.io License](https://img.shields.io/crates/l/rustfs-erasure-codec)](https://crates.io/crates/rustfs-erasure-codec)

[English](README.md) | 中文

`rustfs-erasure-codec` 是一个 Rust 2024 Reed-Solomon 纠删码库，覆盖内存分片、定向恢复、渐进式恢复以及按块流式处理场景。

当前 `9.2.1` 主线提供：

- Classic `GF(2^8)` 与 `GF(2^16)` Reed-Solomon
- Leopard GF8 与 Leopard GF16 编解码器族
- 面向 `galois_8` 的运行时 SIMD 后端分发
- 可复用的验证与恢复 workspace
- 定向恢复与渐进式恢复 API
- 按块流式 encode、verify、reconstruct API
- `no_std` 支持与 WASM 子 crate

可从 [Rust 快速入门](#快速开始)、[Node.js 与浏览器 WASM 指南](wasm/README.md)或[校验与基准测试](#校验与基准测试)开始。

## 安装

默认 `std` 构建：

```toml
[dependencies]
rustfs-erasure-codec = "9.2.1"
```

启用全部支持的 SIMD 后端：

```toml
[dependencies]
rustfs-erasure-codec = { version = "9.2.1", features = ["simd-accel"] }
```

也可以只启用部署平台需要的后端：

```toml
[dependencies]
rustfs-erasure-codec = { version = "9.2.1", features = ["simd-neon"] }   # aarch64
# rustfs-erasure-codec = { version = "9.2.1", features = ["simd-ssse3"] } # x86_64
# rustfs-erasure-codec = { version = "9.2.1", features = ["simd-avx2"] }  # x86_64
# rustfs-erasure-codec = { version = "9.2.1", features = ["simd-avx512"] }# x86_64
# rustfs-erasure-codec = { version = "9.2.1", features = ["simd-gfni"] }  # x86_64
# rustfs-erasure-codec = { version = "9.2.1", features = ["simd-vsx"] }   # powerpc64
```

可选功能 `experimental-small-update` 为 Classic 增量更新提供小块内联差值缓冲区：
每分片不超过 256 个字段元素且每个元素不超过 3 字节时使用，其他情况沿用原路径。
该功能默认关闭，原生性能验证仍在进行。

```toml
rustfs-erasure-codec = { version = "9.2.1", features = ["experimental-small-update"] }
```

默认关闭的 `experimental-matrix-inline512` 功能将矩阵内联存储限制为 512 个字段元素。
它可能减少宽自定义字段的栈占用，但某些宽矩阵会增加堆分配；该功能不保证特定栈大小，
性能验证仍在进行。

```toml
rustfs-erasure-codec = { version = "9.2.1", features = ["experimental-matrix-inline512"] }
```

`experimental-matrix-builder` 进一步为较大的 Vandermonde 矩阵复用求逆工作区，并自动
启用 `experimental-matrix-inline512`。内置 GF8/GF16 支持该路径；自定义字段默认仍使用
原构造流程，只有明确实现 `Field::supports_matrix_workspace_reuse` 才会参与。该功能
默认关闭，尚未完成原生性能验收。

可选功能 `experimental-pr1-kernels` 为 AVX2、AVX-512 和 NEON 构建加入 6+2 生成编码，
为 AVX-512 增加 6+3、8+3、8+4 形状，并为 Classic 恢复加入有界的 AVX2/AVX-512
表驱动行内核；需要同时启用对应 SIMD 功能。表驱动行仅用于已取得稳定切片的串行恢复，
现有并行调度和后端选择保持不变；原生性能验收仍未完成。

```toml
rustfs-erasure-codec = { version = "9.2.1", features = ["simd-avx2", "experimental-pr1-kernels"] }
```

运行时后端分发带有保护；目标 CPU 不支持的 ISA 会安全回退到标量路径。

`experimental-parallel-multi-output` 为并行编码启用更多生成式内核布局及 GFNI 行点积内核，
需要同时启用受支持的 SIMD feature，并沿用已有内核检查、任务预算和后端选择。
GFNI 任务在各输入间保留行累加结果，每个任务处理最多四个输出。原生吞吐验证仍在进行。

## 快速开始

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

如果需要高频校验，优先使用 `verify_with_workspace(...)` 或 `verify_with_buffer(...)` 复用临时缓冲区。
启用 `std` 后，可用 `verify_with_workspace_par(...)` 在所有支持的有限域（包括 tower GF16）
上复用校验暂存区并沿用并行策略。每个并发操作使用自己的 workspace，分片布局变化时会自动调整。
当 Classic 布局只有一个数据分片，且每个校验行的系数都是乘法单位元时，
`verify` 和 `verify_par` 直接用数据分片比对各个校验分片。
[Classic 校验副本比对基准](docs/gf16-fft-final-pairs-2026-12-07.md#compare-classic-parity-copies-directly)
Classic 1+1 布局的校验系数为 1 且分片不超过 16,384 个元素时，串行矩阵编码器直接复制校验分片。
[Classic 小分片复制编码基准](docs/gf16-fft-final-pairs-2026-12-07.md#copy-small-classic-parity-shards-directly)

Classic 的 `verify` 按段重算并比对校验片，每个校验片最多暂存 262,144 个有限域元素。
Classic 矩阵路径的 `verify_par` 和 GF8 的 `verify_opt` 在调度为单任务时沿用这个上限。
所有分片长度检查通过后，发现不匹配即可停止后续分段。调用方提供缓冲区或工作区时仍会重算完整校验片。
Leopard 校验会在调整工作区之前拒绝长度不是 64 字节整数倍的分片。

启用 `std` 时，Classic GF8 的 `verify_opt` 对多数据片、总片数不超过 32、单片大于
16 KiB 的矩阵布局，按调用线程复用校验区。每个线程最多保留 4 MiB 校验数据和少量向量元数据。
当单片至少 512 KiB 且策略选择并行时，先串行校验 16 KiB，再并行处理剩余部分。
快速 XOR 与 Leopard 保持原有路径。需要临时存储可使用 `verify_par`，
需要控制生命周期可使用显式工作区。

`CodecOptions::builder().min_parallel_verify_shard_bytes(bytes)` 只提高 Classic 矩阵校验的
并行门槛，0 表示沿用通用配置，编码和恢复策略不受影响。可用
`verify_parallel_policy(shard_len)` 按有限域元素数查询调度决策。
详见[原机对照与复现方法](docs/verify-opt-controls.md)。

Classic 矩阵路径的 `update` 跳过未变化的分块，并以 256 个元素为单位跳过变化块两端相同的部分。
单点修改最多需要 256 个元素的差值缓冲区。详见[基准与并发压测命令](docs/benchmark-methodology.md#classic-operations-and-concurrent-stress)。

`verify_with_workspace` 先检查传入的分片，再准备并使用校验暂存区。
Classic 单校验片启用 XOR 快速路径时，`verify_with_workspace_par` 也直接使用准备好的暂存区。
[工作区校验基准](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-validated-workspace-buffers)
在 release 构建中，校验片数量和分片长度匹配时，工作区可在常数时间内确认暂存区尺寸。
[工作区尺寸检查基准](docs/gf16-fft-final-pairs-2026-12-07.md#check-prepared-workspace-shape-in-constant-time)
Classic 并行工作区校验在确认输入尺寸并准备校验缓冲后直接执行校验，省去第二次入口校验。
[并行工作区校验基准](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-validated-inputs-in-parallel-workspace-verification)
串行与并行工作区校验复用已确认的首片长度来准备校验暂存区。
[工作区输入校验基准](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-shard-lengths-when-preparing-verify-workspaces)

Leopard 的 `verify` 使用连续的校验暂存区。单个 64 字节校验分片或多个校验分片合计不超过 1 KiB 时，校验暂存区位于栈上。
`verify_par` 走 Leopard GF8 或单校验片 GF16 的整片路径时，也采用这一策略。
[Leopard 校验分配基准](docs/gf16-fft-final-pairs-2026-12-07.md#reduce-leopard-verify-scratch-allocations)
[Leopard 小型多校验片基准](docs/gf16-fft-final-pairs-2026-12-07.md#use-stack-scratch-for-small-leopard-multi-parity-verification)

Leopard GF16 多校验布局的并行校验接口复用并行编码器及其任务限制，
普通 `verify_par` 使用一块连续的校验暂存区。
[GF16 并行校验基准](docs/gf16-fft-final-pairs-2026-12-07.md#parallelize-gf16-multi-parity-verification)
多校验分片达到 1 MiB 时，并行校验接口可在重算完成后并发比对各校验分片，遵循任务限制。
[GF16 并行校验分片比对基准](docs/gf16-fft-final-pairs-2026-12-07.md#compare-large-gf16-parity-shards-in-parallel)
对符合布局要求且至少 2 MiB 的 GF16 多校验分片，如果每段能满足并行配置，
`verify_par` 会按 1 MiB 分段处理并复用校验暂存区。
[GF16 分段校验暂存区基准](docs/gf16-fft-final-pairs-2026-12-07.md#bound-gf16-parallel-verify-scratch-by-striping)
发现校验不匹配后，分段校验继续验证后续段的字节视图，并跳过这些段的校验重算。
[GF16 损坏分片校验基准](docs/gf16-fft-final-pairs-2026-12-07.md#skip-later-gf16-fft-work-after-a-parity-mismatch)

Leopard GF16 布局使用单个校验分片、最多 32 个数据分片，且分片大小至少为 4 MiB 并对齐到 64 字节时，
`verify_par` 分段复用 256 KiB 的校验暂存区。
[GF16 单校验片验证基准](docs/gf16-fft-final-pairs-2026-12-07.md#bound-gf16-single-parity-verify-scratch)

对于缺失模式稳定的重复 `Option<Vec<u8>>` 恢复，可以先准备 workspace：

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

泛型 Classic 恢复可通过 `prepare_reconstruct_workspace(...)` 准备完整计划，
通过 `prepare_reconstruct_data_workspace(...)` 准备数据恢复计划，或通过
`prepare_reconstruct_some_workspace(...)` 固定所需输出。统一使用
`reconstruct_with_workspace(...)` 复用格式、缺失布局及所需的逆矩阵或组合校验行，
支持 tower GF16、`ShardSlot` 和 no_std。计划拥有所需目标，后续修改 required mask
不会改变计划；可通过 `data_targets()` / `parity_targets()` 查询排序后的输出。每次执行前仍检查
分片数量、有效矩阵、缺失位置和长度；布局变化后需重新准备。计划不持有调用者
payload，目标存储可由 `ShardSlot` 单独复用。GF8 原有
`OptionVecReconstructWorkspace` 名称作为别名保留，旧入口继续使用批量执行器。
详见 [英文使用示例](README.md)。

## 主要 API

启用 `std` 后，`reconstruct_with_workspace_par(...)` 复用 Classic 计划，
在每个目标内部按块并行，按顺序完成可能失败的目标初始化。
字段元素需要满足 `Send + Sync`，分片容器留在调用线程。
GF8 `Option<Vec<u8>>` 可通过 `reconstruct_opt_with_workspace_par(...)` 使用批量并行执行器。
多个并发调用可以共享不可变计划，各自提供目标缓冲区。

| 领域 | API |
|---|---|
| Classic 编码 | `galois_8::ReedSolomon`, `galois_16::ReedSolomon` |
| 编解码器选择 | `CodecOptions`, `CodecFamily`, `MatrixMode`, `LeopardMode` |
| 校验复用 | `VerifyWorkspace`, `verify_with_workspace`, `verify_with_workspace_par`, `verify_with_buffer` |
| 恢复复用 | `ReconstructWorkspace<F>`, `prepare_reconstruct_workspace`, `reconstruct_with_workspace`, `OptionVecReconstructWorkspace`, `ShardSlot<T>` |
| 定向恢复 | `reconstruct_some`, `reconstruct_some_opt` |
| 渐进式恢复 | `decode_idx` |
| 增量编码 | `ShardByShard`、`encode_idx` |
| 流式处理 | `stream::encode_stream`, `stream::verify_stream`, `stream::reconstruct_stream`, `reconstruct_stream_from` |

## 编解码器族

`CodecOptions::codec_family` 用于选择算法族。

| Family | 状态 | 说明 |
|---|---|---|
| `Classic` | 完整支持 | 默认族。支持矩阵模式、`update`、`encode_single*`、`decode_idx` 与 `reconstruct_some`。 |
| `LeopardGF8` | 支持 `galois_8` | 基于 FFT 的 GF(2^8) 路径。要求分片长度是 64 字节整数倍，最多 256 个总分片。Classic-only API 会被拒绝。 |
| `LeopardGF16` | 支持高分片数 | 基于 FFT 的 GF(2^16) 路径，面向更高总分片数。Classic-only API 会被拒绝。 |

示例：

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

Leopard family 限制：

- 分片长度必须是 64 字节整数倍
- 所有分片缓冲区长度必须一致
- `decode_idx(...)`、`update(...)`、`encode_single*` 仍然只适用于 Classic

Leopard GF16 编码器按 radix-4 块检查边界，并用四个互不重叠的工作区切片执行蝶形运算。
解码器也按完整 radix-4 块检查边界，并对每个工作分片的有效前缀执行蝶形运算。
[GF16 编码基准](docs/gf16-encoder-radix4-2026-12-07.md) ·
[GF16 解码基准](docs/gf16-decoder-radix4-2026-12-07.md)

`std` 和 `no_std` 构建的正向 FFT 均从共享表读取 radix-2 末级系数。FFT 剪枝只选中一个输出时，末级直接定位目标所在的分片对。
radix-4 计划使用 32 位分片索引。编码器将所有数据组的逆变换 radix-4 块放入一个预分配缓冲区。解码器预分配逆变换计划，正向变换宽度达到 64 个工作分片时也预留计划空间。
在这些宽度下，单输出剪枝直接定位每一级的 radix-4 工作块，多输出剪枝则遍历各级位图中标记的节点，radix-2 末级直接处理对应的分片对。
[GF16 FFT 计划基准](docs/gf16-fft-final-pairs-2026-12-07.md)

GF16 只有一个校验分片时，编码和恢复均以 64 KiB 为单位直接执行字节异或。恢复时对所有存活分片异或，可重建缺失的数据或校验分片。
共享异或内核在处理 64 B 或 128 B 输出时使用固定长度的局部数组，完成后一次性写回。AArch64 的 256 B 输出也使用这个方式。
[GF16 256 B 编解码基准](docs/gf16-fft-final-pairs-2026-12-07.md#256-byte-xor-on-aarch64-and-x86_64) ·
[GF16 128 B 固定长度异或基准](docs/gf16-fft-final-pairs-2026-12-07.md#fixed-128-byte-xor-accumulation)
处理其他输出大小时，每块首次写入可合并前四片输入。后续每次遍历在 x86_64 和 AArch64 上最多累加四片，其他架构最多累加三片。对于不超过 4 KiB 的输出，四路路径可以把末尾单片合并到首次写入。更大的输出在迭代器提供精确片数时也可合并，x86_64 的 `no_std` 构建还可使用片数上界。
[GF16 大分片末尾单片合并基准](docs/gf16-fft-final-pairs-2026-12-07.md#folding-a-trailing-input-into-larger-outputs) ·x86_64 和 AArch64 的分块内核还可以一次遍历写出恰好六片或七片输入的异或结果。八片输入也可一次遍历写出结果，覆盖 AArch64 上的 4–16 KiB 和 x86_64 上的 4–64 KiB 输出。x86_64 的 `std` 七片与八片路径要求迭代器提供精确片数。当分片至少为 8 KiB 时，x86_64 的 `std` 八片单校验恢复路径会传入验证过的存活分片及精确片数。支持 AVX2 或 AVX-512 时，超过 64 KiB 的八片输出按 64 KiB 分块写入，恢复遵循配置的并行策略。
对十六片输入且迭代器提供精确片数的布局，x86_64 的 SIMD 路径从 16 KiB 起在每个块内分两轮处理，每轮累加八片。
[GF16 x86_64 十六片与 AVX2 基准](docs/gf16-fft-final-pairs-2026-12-07.md#sixteen-input-simd-batches-and-avx2-dispatch) ·
[GF16 x86_64 分块异或基准](docs/gf16-fft-final-pairs-2026-12-07.md#tiled-eight-input-xor-on-x86_64) ·
[GF16 x86_64 八片恢复基准](docs/gf16-fft-final-pairs-2026-12-07.md#exact-count-for-eight-input-recovery) ·
[GF16 大分片八路异或基准](docs/gf16-fft-final-pairs-2026-12-07.md#larger-eight-input-xor-outputs) ·
[GF16 六路与七路异或基准](docs/gf16-fft-final-pairs-2026-12-07.md#one-pass-xor-for-six-or-seven-inputs) ·
[GF16 短分片五路异或基准](docs/gf16-fft-final-pairs-2026-12-07.md#five-input-initial-xor-for-short-outputs) ·
[GF16 AArch64 四路异或基准](docs/gf16-fft-final-pairs-2026-12-07.md#four-input-xor-on-aarch64)
当有两片或三片数据、分片大小为 128 B 至 4032 B 时，编码和单分片恢复均可一次遍历将异或结果直接写入输出。
[GF16 短分片单路恢复基准](docs/gf16-fft-final-pairs-2026-12-07.md#direct-recovery-for-two-or-three-inputs) ·
[GF16 两路与三路短分片编码基准](docs/gf16-fft-final-pairs-2026-12-07.md#direct-encoding-for-two-or-three-inputs) ·
[GF16 x86_64 四路异或基准](docs/gf16-fft-final-pairs-2026-12-07.md#four-input-xor-on-x86_64) ·
在 x86_64 的 `std` 构建中，至少四片输入的布局从 256 B 起启用 SIMD 分派，所有布局从 4 KiB 起启用。分派优先选择 AVX-512F 与 AVX-512BW，其次是 AVX2，最后使用可移植路径。
[GF16 短输出 SIMD 基准](docs/gf16-fft-final-pairs-2026-12-07.md#x86_64-simd-for-short-single-parity-outputs) ·
[GF16 x86_64 AVX-512 基准](docs/gf16-fft-final-pairs-2026-12-07.md#avx-512-single-parity-xor-on-x86_64) ·
[GF16 x86_64 AVX2 基准](docs/gf16-fft-final-pairs-2026-12-07.md#avx2-single-parity-xor-on-x86_64) ·
[GF16 双平台异或基准](docs/gf16-fft-final-pairs-2026-12-07.md#fused-initial-xor-on-linux-and-macos) ·
[GF16 单校验编码基准](docs/gf16-fft-final-pairs-2026-12-07.md#direct-single-parity-encoding) ·
[GF16 单校验恢复基准](docs/gf16-fft-final-pairs-2026-12-07.md#direct-single-parity-recovery) ·
[GF16 单校验尾块基准](docs/gf16-fft-final-pairs-2026-12-07.md#balance-gf16-single-parity-tail-jobs)

16+1 布局中，当分片大于 64 KiB 且小于 128 KiB 时，两个并行异或任务以 16 KiB 为单位分配工作量。
启用 `std` 时，`encode_par` 和 `encode_sep_par` 的 GF16 单校验编码复用该调度器，
遵循编解码器的任务上限、最小分片尺寸和最小任务尺寸。
[GF16 单校验并行编码基准](docs/gf16-fft-final-pairs-2026-12-07.md#parallelize-gf16-single-parity-encoding)
在 AArch64 上，有八个输入的 64 KiB 并行异或任务使用八路内核处理四个 16 KiB 子块。
[GF16 并行异或分块基准](docs/gf16-fft-final-pairs-2026-12-07.md#tile-eight-input-parallel-xor-on-aarch64)
在 x86_64 上，8+1 GF16 分片大于 64 KiB 且不超过 80 KiB 时，两个并行异或任务
按 64 字节边界近似均分。
[GF16 x86_64 短尾块基准](docs/gf16-fft-final-pairs-2026-12-07.md#balance-eight-input-xor-tail-jobs-on-x86_64)

启用 `std` 时，`encode_par` 和 `encode_sep_par` 也可按 64 KiB FFT 块并行处理 GF16
多校验编码。该路径覆盖最多 64 个数据分片和 2–16 个校验分片，默认最小分片尺寸为
256 KiB。每个任务写入独立的校验区间。
[GF16 并行 FFT 编码基准](docs/gf16-fft-final-pairs-2026-12-07.md#parallelize-multi-parity-gf16-encoding)
当完整 FFT 块能在可用任务间均分时，由最后一个任务同时处理分配到的完整块和短尾块。
[GF16 FFT 尾块均分基准](docs/gf16-fft-final-pairs-2026-12-07.md#balance-parallel-gf16-fft-encoding-with-short-tails)

数据分片全部可用且数量至少为校验分片的两倍时，校验恢复复用 Leopard 编码器。
多块恢复遵循编解码器的并行任务上限和最小尺寸。只有一个恢复目标时，调度器直接把互不重叠的输出切片交给 Rayon，设置每任务最小字节数时也适用。有多个恢复目标时，所有任务的输出切片集中存放在一个缓冲区中。调度器根据实际分组数预留空间，可内联存放最多四个任务范围和三十二个输出切片，覆盖四个任务各写入八个目标的布局。通用恢复路径将请求的缺失分片暂存在同一块缓冲区内，解码完成后按分片顺序写回。选择性恢复只写入请求的缺失校验分片。
启用 `std` 时，通用路径在每个调用线程复用一块最多 128 KiB 的暂存区。
[Leopard 暂存区缓存基准](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-leopard-recovery-staging-on-the-calling-thread) ·
[Leopard 八输出视图基准](docs/gf16-fft-final-pairs-2026-12-07.md#inline-parallel-views-for-eight-leopard-outputs) ·
[Leopard 恢复暂存缓冲基准](docs/gf16-fft-final-pairs-2026-12-07.md#one-staging-buffer-for-generic-leopard-recovery) ·
[Leopard 实际分组容量基准](docs/gf16-fft-final-pairs-2026-12-07.md#reserve-storage-for-actual-recovery-groups) ·
[Leopard 内联任务存储基准](docs/gf16-fft-final-pairs-2026-12-07.md#inline-job-storage-for-multiple-destinations) ·
[Leopard 多目标恢复基准](docs/gf16-fft-final-pairs-2026-12-07.md#shared-slice-storage-for-multiple-destinations) ·
[Leopard 并行恢复基准](docs/gf16-fft-final-pairs-2026-12-07.md#single-destination-recovery-with-a-job-size-minimum)
GF16 恢复可直接计算稀疏错误定位器。擦除位置和校验填充合计最多 16 项，总查表次数最多 4,096 次。
超出稀疏预算时，GF16 对变换宽度不超过 8,192 的布局按实际宽度构建错误定位器。
启用 `std` 时，相同宽度的计划共享惰性初始化的对数谱。小端 ARM64 上，变换宽度超过 8,192 且使用全域定位器时，
`std` 和 `no_std` 构建均使用 NEON 批量处理两次 Walsh 变换首阶段的 radix-4 蝶形，逐点乘积采用向量化的 32 位模约减。
[GF16 定位器变换性能记录](docs/gf16-truncated-fwht-evaluation-2026-11-01.md#interleaved-neon-for-the-first-radix-4-stage)

`no_std` 的稀疏恢复计划可内联存储最多 256 个定位器值。有界 Walsh 变换复用定位器缓冲区存放临时对数谱。
[GF16 定位器存储基准](docs/gf16-nostd-scratch-2026-11-01.md#compact-locator-storage)

ARM64 的 GF16 恢复在 `std` 和 `no_std` 构建中均对完整的工作区分片批量执行形式导数异或。
启用 `std` 时，还会在每个块的 IFFT 前只清零一次输入尾部，连续的完整填充分片合并清零。
小端 ARM64 的 GF16 恢复使用融合转换，64 条工作分片的完整 64 KiB 块可在 4 MiB 限额内复用工作区。
NEON 在初始化时缓存 16 个基向量的对数。查找表在每个 4 位位置计算四个基向量的乘积，通过向量异或展开表项，并分别写入高、低字节表。
ARM64 的 GF16 蝶形一次遍历更新两条工作分片。每个 radix-4 块中，系数相同的两组蝶形共用一张查找表。
工作分片为 64 字节时，两组蝶形只需将查找表加载到 NEON 寄存器一次。
GF16 恢复的工作分片达到 8 KiB 时，每个 radix-4 块由 NEON 一次遍历处理，两层蝶形之间的高、低字节都保存在寄存器中。
[GF16 蝶形基准](docs/gf16-neon-butterfly-2026-12-07.md) ·
[GF16 查找表基准](docs/gf16-neon-nibble-tables-2026-12-07.md) ·
[GF16 工作区基准](docs/gf16-nostd-scratch-2026-11-01.md#standard-aarch64-fused-workspace) ·
[GF16 形式导数基准](docs/gf16-derivative-grouping-2026-12-06.md) ·
[GF16 填充清零基准](docs/gf16-padding-clear-evaluation-2026-11-01.md#batched-padding-clear-on-aarch64)

GF16 正向 FFT 剪枝在单目标时直接使用分片位置，多目标时使用紧凑位图。
通过 `ReconstructShard` 恢复时，Leopard 只暂存请求的缺失分片，并按分片顺序写回。解码器只为请求的分片绑定可写视图。

## 矩阵模式

`CodecOptions::matrix_mode` 只对 `CodecFamily::Classic` 生效：

- `Vandermonde`
- `Cauchy`
- `JerasureLike`
- `Custom`

通过 `ReedSolomon::with_par1_matrix(...)` 读取或生成旧版 PARv1 校验。某些擦除组合会产生奇异解码矩阵。

如需兼容既有 classic 载荷布局，保持 `MatrixMode::Vandermonde`。

```rust
use rustfs_erasure_codec::galois_8::ReedSolomon;
use rustfs_erasure_codec::CodecOptions;

let custom_rows = vec![vec![1u8, 1, 1], vec![1u8, 2, 4]];
let rs = ReedSolomon::with_custom_matrix(3, 2, &custom_rows, CodecOptions::default()).unwrap();
```

## 内存复用

`ShardSlot<T>` 允许重复恢复流程保留缺失分片的底层缓冲区：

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

对于 `galois_8` 的 SIMD 敏感负载，可以使用对齐分片辅助接口：

- `rustfs_erasure_codec::galois_8::alloc_aligned_shards(...)`
- `galois_8::ReedSolomon::alloc_aligned(...)`

## 编码格式身份

`rs.encoding_format()` 统一描述已解析的算法族、分片数和有效矩阵，供编码器相等性及恢复 workspace 兼容判断使用。
调用 `rs.encoding_format().stable_id_bytes()` 可按需生成完整、版本化的标识字节，作为独立元数据保存并在使用持久化分片前比较；它不插入分片内容，也不用于自动创建 codec。
内置 GF8 和 tower GF16 提供可移植身份；自定义 Field 未声明稳定字段合同时返回 `None`。缓存、后端和线程配置不改变编码身份，序列化不进入编码及恢复热路径。

## 流式处理

流式接口位于 `rustfs_erasure_codec::stream`，默认 `std` 特性下可用。

主要入口：

- `stream::StreamCodec`：类似 Go `NewStream()` 的高层封装，内置 `StreamOptions` 与可复用 `StreamWorkspace`
- `encode_stream(...)`
- `verify_stream(...)`
- `reconstruct_stream_from(...)`：独立 `Option<Read>` / `Option<Write>` 输入输出
- `reconstruct_data_stream_from(...)`：仅恢复缺失数据流到独立 writer（支持 `data_shards` 或 `total_shards` 长度）
- `reconstruct_stream(...)`：兼容原有 `Cursor<Vec<u8>>` 调用
- `split_stream(...)` / `join_stream(...)`：有界内存流式切分与合并

用 `StreamCodec::with_read_io_mode(...)` 和 `with_write_io_mode(...)` 独立配置读写调度。大块恢复使用编解码器的 `ParallelPolicy`。
启用 `StreamCodec::with_strict_validation(true)` 后，流式编码和校验要求输入等长且非空。长度错误时保留先前已写入的校验块。默认编码仍会补零。

重复处理时，可创建 `stream::StreamWorkspace::new()`，作为最后一个参数传给
`encode_stream_with_workspace`、`verify_stream_with_workspace`、
`reconstruct_stream_from_with_workspace`、`reconstruct_data_stream_from_with_workspace` 或 `reconstruct_stream_with_workspace`。
工作区跨调用复用缓冲区，并在编码格式及缺失模式兼容时复用恢复系数。
块长和流长度可变化，缓冲区保留高水位容量，调用 `clear()` 释放工作区存储。
每个并发操作使用独立的工作区。

当前范围：

- 实现在 Classic `galois_8` 路径上
- 通过 `StreamOptions` 做按块处理
- I/O 前校验端点布局和可恢复性，每块写入前校验输入长度一致性
- Leopard-family 编解码器会返回 `UnsupportedCodecFamily`

对文件及其他非 Seek 外部流，使用 `reconstruct_stream_from` 做有界内存恢复。
两个数组各有 total-shards 个槽：`Some(reader)` 明确表示存在且对应 writer 必须为 `None`；缺失位置用 `None` reader 和 `Some(writer)`。
即使为空数据集，也必须有至少 data-shards 个存在的 reader。接口从当前读写位置推进，处理短读写及中断；失败后可能保留已写前缀，不自动 flush。
旧 Cursor 接口仍以空 Vec 推断缺失，输出仍驻留内存。详见[本轮核查及示例](docs/erasure-codec-completion-audit-2026-10-17.md)。

## 运行时后端控制

环境变量：

- `RSE_BACKEND_OVERRIDE`
- `RSE_STRICT_BACKEND_OVERRIDE=1`

未设置或设置为 `auto` 的 `RSE_BACKEND_OVERRIDE` 会在平台支持时允许 generated SIMD encode code。任何已识别的显式 override（包括 `scalar`）都会使用所选 generic backend，并绕过 generated SIMD codegen。
已识别的显式后端名包括 `scalar`、`rust-neon`、`rust-ssse3`、`rust-avx2`、`rust-avx512`、`rust-gfni-avx2`、`rust-gfni-avx512` 和 `rust-vsx`。

检查当前后端：

- `galois_8::active_backend_name()`
- `galois_8::active_backend_kind()`
- `galois_8::active_backend_id()`

## 调优与剖析

常用 `CodecOptions` 参数：

- `fast_one_parity`
- `inversion_cache`
- `inversion_cache_capacity`
- `inversion_cache_max_bytes`
- `max_parallel_jobs`
- `min_parallel_shard_bytes` / `min_bytes_per_job` / `CodecOptionsBuilder::auto_parallel_for_shard_size(...)`

x86_64 和 AArch64 上，Classic 启用 `fast_one_parity`、布局含 4–16 个数据分片、
每片至少 256 KiB，且有限域提供通过验证的 GF8 字节视图时，编码器按块计算 XOR。
[Classic 大分片 XOR 基准](docs/gf16-fft-final-pairs-2026-12-07.md#block-large-classic-single-parity-xor)
串行重建在相同条件下也会按块计算 XOR，用于恢复一个缺失的数据分片或校验分片。
[Classic 单校验分片重建基准](docs/gf16-fft-final-pairs-2026-12-07.md#use-blocked-xor-for-classic-single-parity-recovery)
并行重建对符合条件且至少 4 MiB 的分片也按块计算 XOR，任务数受重建策略和当前 Rayon 池容量约束。
[Classic 并行重建基准](docs/gf16-fft-final-pairs-2026-12-07.md#parallelize-blocked-xor-for-classic-single-parity-recovery)
在特征为 2 的有限域中，Classic `fast_one_parity` 恢复数据分片时直接使用全 1 校验行，跳过逆矩阵构建和查找。
[Classic 单校验分片重建计划基准](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-the-parity-row-in-classic-single-parity-plans)
Classic GF8 单校验分片在 4–16 个数据分片、每片 64–256 B 的布局中，串行重建使用直接 XOR。
[Classic 小分片重建基准](docs/gf16-fft-final-pairs-2026-12-07.md#use-direct-xor-for-small-classic-single-parity-recovery)
泛型 Classic `fast_one_parity` 串行重建直接借用单个缺失分片及其两侧的幸存分片。
[Classic 单目标重建基准](docs/gf16-fft-final-pairs-2026-12-07.md#borrow-the-single-classic-recovery-destination-directly)
对于特征为 2 的有限域，普通串行 `reconstruct`、`reconstruct_data` 和 `reconstruct_some`
可在验证布局后直接恢复指定的单个缺失分片。
[Classic 无需准备工作区的单校验分片恢复基准](docs/gf16-fft-final-pairs-2026-12-07.md#recover-a-single-classic-erasure-directly-after-validation)
Classic 重建先验证首个分片的长度，再用该长度检查首个缺片之前的其余分片。
[Classic 齐备分片扫描基准](docs/gf16-fft-final-pairs-2026-12-07.md#compare-present-shard-lengths-against-one-validated-length)
复用 Classic 重建工作区时，逐片对照预备长度和缺片位置。发现差异后按顺序校验其余分片长度。
[Classic 工作区校验基准](docs/gf16-fft-final-pairs-2026-12-07.md#match-prepared-classic-workspace-layouts-directly)
独立构建但有效格式相同的编解码器可以共享重建工作区。格式比较按行优先顺序一次比较连续的矩阵系数。
[工作区格式比较基准](docs/gf16-fft-final-pairs-2026-12-07.md#compare-workspace-format-coefficients-contiguously)
当重建策略选用单任务时，Classic 工作区的并行入口复用串行重建的单校验分片内核。
[Classic 工作区串行回退基准](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-serial-kernels-in-parallel-classic-workspace-fallbacks)
使用 `Option<Vec<u8>>` 的 Classic `fast_one_parity` 串行重建直接绑定唯一请求的缺片。
[Classic Option 单目标重建基准](docs/gf16-fft-final-pairs-2026-12-07.md#bind-the-single-classic-option-destination-directly)
重建策略选用串行执行时，Classic `fast_one_parity` 的 `reconstruct_opt` 和 `reconstruct_data_opt`
在验证布局后可直接恢复缺失的首个数据分片。
[Classic 无工作区 Option 重建基准](docs/gf16-fft-final-pairs-2026-12-07.md#recover-a-serial-classic-option-erasure-without-building-a-plan)
Classic `fast_one_parity` 串行 `reconstruct_opt` 可用首个数据分片初始化不超过 256 B 的缺失校验分片。
[Classic 末尾校验分片恢复基准](docs/gf16-fft-final-pairs-2026-12-07.md#recover-a-final-classic-option-parity-shard-directly)
Classic GF8 单校验 Option 串行重建在仅缺首个数据分片、每片不超过 256 B 时也走短分片 XOR 路径。
首个数据分片和末尾校验分片的恢复在 64 B、128 B，以及 AArch64 的 256 B 分片上共用固定宽度异或累加。
[Classic 短分片 Option 恢复基准](docs/gf16-fft-final-pairs-2026-12-07.md#accelerate-short-classic-option-erasure-recovery)
仅缺末尾校验分片时，Classic GF8 串行 `reconstruct_opt` 验证存活分片后直接恢复校验分片，省去构造恢复计划。每片不超过 256 B 时使用短分片 XOR。
[Classic 末尾校验分片无计划恢复基准](docs/gf16-fft-final-pairs-2026-12-07.md#skip-the-plan-for-short-classic-final-parity-recovery)
Classic GF8 单校验 Option 串行恢复在仅缺中间数据片，以及已验证的工作区只请求恢复一个缺片时，均可对不超过 256 B 的分片使用短分片 XOR。
[Classic 短分片计划恢复基准](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-short-xor-for-planned-classic-option-recovery)
Classic GF8 启用 `fast_one_parity` 时，`reconstruct_opt_with_workspace_par` 和 `reconstruct_some_opt` 在仅请求一个不超过 256 B 的缺片、且对应阶段选择串行时，也直接使用短分片 XOR。
[并行入口的串行回退基准](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-short-xor-in-parallel-option-entry-points)
Classic GF8 单校验模式下，仅缺中间数据片且策略选择串行时，无工作区 Option 恢复在验证分片长度后直接计算缺片。
[中间缺片恢复基准](docs/gf16-fft-final-pairs-2026-12-07.md#skip-interior-classic-option-recovery-plans)
[Classic 恢复优化相对原主干的合并对照](docs/gf16-fft-final-pairs-2026-12-07.md#validate-combined-classic-option-recovery)
`encode_sep_par` 和 `encode_par` 在分片至少为 4 MiB、满足上述条件且编码器策略与当前 Rayon 池均允许两个任务时，
将校验分片分成两个区间处理。
[Classic 并行 XOR 基准](docs/gf16-fft-final-pairs-2026-12-07.md#parallelize-large-classic-single-parity-xor)
Classic 并行校验接口通过同一路径重算符合条件的校验分片，再与传入的校验分片比对。
[Classic 并行校验基准](docs/gf16-fft-final-pairs-2026-12-07.md#parallelize-large-classic-single-parity-verification)
普通 `verify_par` 对符合条件的 Classic 字节分片先校验前 16 KiB，再调度两个任务。
每个任务复用栈缓冲区，按 64 KiB 分段重算和比对剩余部分。任一任务发现不匹配后，其他任务可在下一段前结束。
[Classic 分段校验基准](docs/gf16-fft-final-pairs-2026-12-07.md#verify-large-classic-xor-parity-in-tiles)
[Classic 校验提前结束基准](docs/gf16-fft-final-pairs-2026-12-07.md#stop-classic-xor-verification-after-a-mismatch)

Classic 逆矩阵缓存同时受条目数和字节预算限制，每个 codec 默认预算为 8 MiB。
`inversion_cache_max_bytes(0)` 选择默认预算，正数设置具体字节数。
`reconstruction_cache_memory()` 返回保留条目数、计费字节数和预算。
计费覆盖矩阵存储与 key 容量；LRU 管理结构、Arc 计数器、分配器开销和淘汰后仍被
外部 workspace 持有的矩阵需单独计算。超预算条目在当前调用中使用，已有缓存条目继续保留。

Classic 缓存请求在加锁前对借用的缺失索引计算哈希，查询、替换和插入复用该值。
内存快照在同一个状态锁下读取条目数和计费字节数。

Classic 布局的数据分片数至少为 64，且缺失 1～4 个数据分片时，缓存仅保留缺失行系数，
幸存系统数据行使用隐式单位行表示。`reconstruction_cache_memory()` 按实际系数及缺失行
元数据计费，恢复计划和渐进式解码通过同一组逻辑逆矩阵系数执行。

Leopard GF8/GF16 编码器每个调用线程最多保留两个布局，每个 family 的工作缓冲区
合计预算为 4 MiB，计划合计预算另为 1 MiB。GF16 解码在超预算调用后保留已有工作缓存。
完整解码工作区超过线程缓存预算时，仅处理短尾块的并行任务按尾块长度申请工作区。
共享解码计划缓存同时受 16 项和 8 MiB 的 key/plan 存储预算限制。
[GF16 尾块工作区基准](docs/gf16-fft-final-pairs-2026-12-07.md#size-uncached-gf16-decode-work-to-the-tail)

x86_64 的 `std` 构建在启用 AVX2 或 SSSE3 时融合字节转换与乘法，可直接按 FFT 工作区
大小计入缓存预算，无需分配转换暂存区。
[GF16 x86_64 工作区基准](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-gf16-work-at-the-x86-cache-limit)
所需 FFT 工作区为已缓存容量的 75% 至 100%，且现有转换暂存区足够时，解码器复用原有分配，
并按本次布局调整工作分片数及步长。
[GF16 混合尺寸工作区基准](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-gf16-work-across-nearby-chunk-lengths) ·
[GF16 跨布局工作区基准](docs/gf16-fft-final-pairs-2026-12-07.md#reuse-gf16-work-across-fft-layouts)

GF16 FFT 恢复中，分片大于 64 KiB 且不超过 96 KiB 时，若完整工作区超出缓存预算，
且调整后的第二个任务可纳入线程缓存，第一个任务处理 48 KiB，第二个任务处理剩余数据。
[GF16 FFT 尾块调度基准](docs/gf16-fft-final-pairs-2026-12-07.md#balance-wide-gf16-fft-tail-jobs)
对于 128 条 FFT 工作分片，若增大第二个任务会超出缓存预算，则按 32 KiB 分块，
在并行配置允许时使用第三个 worker。
[GF16 FFT 三任务基准](docs/gf16-fft-final-pairs-2026-12-07.md#use-a-third-worker-for-wide-gf16-fft-recovery)

启用 `std` 时，同一布局及缺失模式的并发 GF16 解码计划请求共享一次在途构建。
弱引用登记最多包含 16 个 key，key 存储计费上限为 128 KiB。达到任一上限后，
新 key 独立构建。超预算计划也可由当前调用共同使用，其存储在这些调用使用完毕后释放。

GF16 布局超过 256 个分片且擦除不超过 8 个时，计划键只保存缺失数据和校验分片的下标。
宽布局的擦除更多时使用位图，最多 256 个分片的布局沿用存在掩码。热查询借用对应的表示，并在共享缓存锁外计算哈希。
检索用的位图在栈上构建，未命中时复用该哈希完成复查和插入。

并行策略环境变量：

- `RS_PARALLEL_POLICY_MIN_PARALLEL_SHARD_BYTES`
- `RS_PARALLEL_POLICY_MIN_BYTES_PER_JOB`
- `RS_PARALLEL_POLICY_MAX_JOBS`
- `RS_PARALLEL_POLICY_L2_CACHE_BYTES`
- `RS_PARALLEL_POLICY_DEBUG`

可选指标：

- `benchmark-metrics` feature
- `leopard_gf8_profile_stats()`
- `reset_leopard_gf8_profile_stats()`

## 校验与基准测试

在仓库根目录使用当前 stable Rust 运行：

```bash
cargo test --locked --workspace --exclude rustfs-erasure-codec-fuzz --features simd-accel
cargo test --locked -p rustfs-erasure-codec --no-default-features --features simd-accel
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
```

运行 `cargo test --locked -p rustfs-erasure-codec --test codec_contract_matrix`
可验证 [fuzz harness](fuzz/README.md) 共用的编解码契约。[WASM 指南](wasm/README.md#maintenance)
提供 Rust 宿主测试以及 Node.js、Chromium 的集成测试命令。

用固定种子复现 release 压测，并检查 Criterion 计划基准能否执行所有用例：

```bash
RSE_STRESS_ROUNDS=128 RSE_STRESS_SEED=1234 cargo test --locked --release \
  -p rustfs-erasure-codec --features 'simd-accel benchmark-metrics' \
  --test codec_stress sustained_codec_stress -- --exact --ignored --nocapture
cargo bench --locked --bench reconstruct_plans -- --test
```

压测覆盖共享 codec、恢复字节及缓存上限。Criterion 的 `--test` 模式用于功能检查。
测量吞吐可运行 `cargo bench --locked --bench galois_backend --features simd-accel`。

后端敏感的性能工作应使用 ABBA drift gate：

```bash
RSE_ABBA_BACKEND=auto \
RSE_ABBA_SAMPLE_SIZE=20 \
RSE_ABBA_WARMUP_TIME=2 \
RSE_ABBA_MEASUREMENT_TIME=2 \
bash scripts/run_galois_backend_abba.sh <baseline-ref> <candidate-ref>
```

脚本在 A1 前完成两版预编译。A1/A2 或 B1/B2 任一漂移超限时，整轮不做性能归因。
x86_64 和 aarch64 的指令集对照请参阅[双架构实测与回放](docs/gf8-isa-acceptance-2026-12-19.md)。
原始数据可用 `cargo xtask replay-isa` 离线复核。

推荐参考：

- [docs/benchmark-methodology.md](docs/benchmark-methodology.md)
- [docs/README-performance-index.md](docs/README-performance-index.md)
- [docs/ec-klauspost-feature-comparison.md](docs/ec-klauspost-feature-comparison.md)
- [scripts/README.md](scripts/README.md)

## 项目来源

版本 `0.9.0` 到 `6.0.0` 最初由
[Darren Ldl](https://github.com/darrenldl) 创建，并由
[rust-rse](https://github.com/rust-rse) 社区继续维护。

自 `7.0.0` 起，本项目由
[houseme/rustfs-erasure-codec](https://github.com/houseme/rustfs-erasure-codec)
维护，包含 Rust 2024 重构、运行时 SIMD 架构、Leopard 编解码器族和 RustFS 兼容性加固。

## 贡献

欢迎贡献。对于后端敏感、基准敏感或编解码器族相关改动，建议附带聚焦验证结果。

## 许可证

本项目采用 MIT License，详见 [LICENSE](LICENSE)。
