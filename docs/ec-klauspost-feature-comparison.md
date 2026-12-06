# rustfs-erasure-codec vs klauspost/reedsolomon 功能对比分析

## 2026-12-06 复核

本次审查的 Rust 基线为 `e5e7cef84e2a58f7d999ad51c3d3ec9be1f67fe2`。
Go 参考实现固定为 [`25e5c5227103dc948f3e1888a8c9d62be1bafd1e`](https://github.com/klauspost/reedsolomon/tree/25e5c5227103dc948f3e1888a8c9d62be1bafd1e)。
后文是 8.0.3 的历史快照。

### 指定提交

检查了借用掩码与拥有型键的哈希等价、LRU 命中时的顺序更新、缓存保留预算、
相同模式的并发冷构造、初始化 panic 后等待者重试，以及旧构造清理与新注册之间的竞争。
未发现该提交引入的正确性回归。预先计算的哈希由共享的 hasher 生成，查找仍比较分片数和完整掩码，
计划计算及等待都在缓存互斥锁之外。

### 当前编解码

| 路径 | 审查与交付 |
|---|---|
| Classic 批量编码、校验、恢复 | Vandermonde、Cauchy、Jerasure、单校验 XOR 和相同的自定义矩阵均完成 Go/Rust 全部校验字节比对及双向恢复。 |
| Classic 增量编码 | `encode_idx` 复用现有字段内核，在校验分片初始化为零后按任意顺序累加。需要索引 0 初始化语义的调用可继续使用原 API。 |
| Classic 渐进解码 | 修复标记超过 `k` 个可用分片时无法恢复的问题。每轮使用固定掩码选出的前 `k` 个输入，拒绝掩码外的输入，并支持对等长的局部结果列表执行 XOR 合并。Rust 仍允许将生存分片也作为输出。 |
| Leopard GF8 / GF16 | 验证了两种格式及 `AsNeeded` 的 254+3 自动选择，Go/Rust 的校验字节一致且可以双向恢复混合数据和校验擦除。GF8 与 GF16 均已在稀疏目标场景跳过不影响输出的正向 FFT 子树，且两者均支持多块 Rayon 并行解码。错误定位仍按全部擦除计算。 |
| 选择性恢复 | Rust 按请求分配和发布目标。Go Leopard 根据掩码长度决定恢复全部分片或仅恢复数据分片。 |
| 流式编码与恢复 | 两端的流式编解码适用于 Classic。Rust 已补齐 `stream::StreamCodec`、`split_stream`、`join_stream`、`reconstruct_data_stream_from`（含 `StreamWorkspace` 版本）、读写独立并发配置（`StreamCodec::with_read_io_mode` / `with_write_io_mode`）及大块并行恢复计算。需要与 Go 一致的编码和校验输入检查时可启用 `with_strict_validation(true)`。 |
| 构造与载荷 | Rust 默认 Classic，使用 `AsNeeded` 可在超过 256 分片时自动选择 Leopard GF16；已补齐 `shard_size_multiple()`、`join_to_writer()`、`with_par1_matrix()` 及 `CodecOptions` 并发策略构造选项（`min_parallel_shard_bytes` / `min_bytes_per_job` / `auto_parallel_for_shard_size`）。零校验构造保持 `Err(Error::TooFewParityShards)` 契约不变。Rust 的 Classic `galois_16` 与 Go Leopard GF16 是不同格式。 |

增量校验更新的产物使用同一编码矩阵。Rust 的 `update` 接受只读的旧数据和新数据，
向校验缓冲区写入结果。Go 的 `Update` 将传入的旧数据缓冲区用作差分暂存。
Leopard 两端均不支持索引增量编解码和校验更新。

固定来源的 Go 校验向量已加入 Rust 测试。双向验证另用完整数据和校验分片交叉校验，
并分别验证了 Classic 五种配置的逆序增量编码和分批恢复。

### 本机性能与验证

在 macOS ARM64 上使用 Rust stable 1.100.1、release 和 `simd-accel`，
对 `reconstruct_some_opt` 串行执行 A1–B1–B2–A2。A 是指定提交，B 是本次实现。
每个进程预热 1 秒后采样至少 1.7 秒，在每轮之间将擦除位置恢复为 `None`。
表中为每次调用的平均耗时，单位为毫秒。短预热试跑有多组漂移超过 5%，未用于表中结论。
下表每组的 A、B 各自两轮漂移均在 5% 以内。结果仅代表本机这些布局。

| 数据+校验 | 每分片字节 | 擦除/请求 | A1 | B1 | B2 | A2 | 耗时变化 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 64+16 | 32,832 | 8/1 | 1.481 | 1.285 | 1.276 | 1.453 | −12.7% |
| 64+16 | 32,768 | 8/8 | 1.589 | 1.580 | 1.529 | 1.540 | −0.7%，处于漂移范围内 |
| 100+23 | 65,536 | 12/1 | 5.793 | 4.861 | 4.963 | 5.803 | −15.3% |

全工作区 SIMD 测试、`no_std + SIMD` 单元测试、已发布 9.0.0 的兼容性验证和
`wasm32-unknown-unknown`、`x86_64-apple-darwin` 编译检查通过。

### 单块校验恢复性能

数据分片齐全、数量至少是校验分片的两倍时，单块 Leopard 校验恢复复用编码 FFT。
GF8 分片最大 32 KiB，GF16 最大 64 KiB。调用仍按请求写入缺失校验分片。

在 macOS ARM64 上使用 release、`simd-accel` 和单线程，与 `667fdadb` 对照。
每轮擦除首个及末个校验分片，仅请求末个，复用调用方的 `ShardSlot`。
每次独立进程预热 0.8 秒、采样至少 1.4 秒，按 A1–B1–B2–A2 执行。
两侧漂移均以 5% 为上限。GF8 首轮超限，表中使用单独复测。

| 编解码器 | 数据+校验 | 每分片字节 | A1 µs | B1 µs | B2 µs | A2 µs | 平均耗时变化 |
|---|---:|---:|---:|---:|---:|---:|---:|
| Leopard GF8 | 64+16 | 32,768 | 1255.690 | 245.612 | 245.899 | 1254.014 | −80.4% |
| Leopard GF16 | 32+7 | 65,536 | 1019.063 | 304.207 | 308.281 | 1021.362 | −70.0% |
| Leopard GF16 | 254+3 | 256 | 75.343 | 14.275 | 14.241 | 74.791 | −81.0% |

同批常规编码与混合擦除对照的耗时变化介于 −0.51% 和 +0.26%。
结果覆盖上述本机负载和编码格式。

### 多块校验恢复性能

多块校验恢复也复用编码 FFT，沿用 Leopard 解码的并行任务上限和尺寸阈值。
每个任务持有请求分片的独立字节区间，分片尾部按实际长度写回。
调用方仍可用 `max_parallel_jobs(1)` 选择串行恢复。

在 macOS ARM64 上使用 release、`simd-accel` 和四线程 Rayon 池，与 `b9203998` 对照。
每次独立进程预热 0.8 秒、采样至少 1.4 秒。A1–B1–B2–A2 两侧重复均满足 5% 漂移上限。
每轮擦除首个及末个校验分片，仅恢复末个，复用调用方的 `ShardSlot`。
表中为每次调用的平均耗时，单位为毫秒。

| 编解码器 | 数据+校验 | 每分片字节 | 任务上限 | A1 | B1 | B2 | A2 | 平均耗时变化 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Leopard GF8 | 64+16 | 524,352 | 4 | 6.337 | 1.335 | 1.329 | 6.355 | −79.0% |
| Leopard GF16 | 32+7 | 524,352 | 4 | 2.914 | 0.923 | 0.920 | 2.908 | −68.4% |
| Leopard GF16 | 254+3 | 131,136 | 1 | 20.797 | 3.330 | 3.351 | 20.892 | −84.0% |
| Leopard GF16 | 16+8 | 524,352 | 4 | 1.390 | 0.503 | 0.527 | 1.458 | −63.8% |

同批混合擦除与原有单块路径对照的变化介于 −0.65% 和 +0.49%。
结果覆盖上述本机负载。

### GF16 选择性恢复的剪枝暂存

只恢复一个目标时，正向 FFT 直接用目标位置判断每个块。多个目标只存储内部节点的位图，
宽度不超过 1,024 时放在栈内，宽度为 65,536 时位图请求最多 8 KiB。
错误定位仍计入全部擦除。恢复只写入请求的分片。

本机 macOS ARM64、release、`simd-accel`、单工作线程，对照 `2b1d5aee`。
每次恢复复用已预热的同一计划和调用方 `ShardSlot`。每个进程预热 0.8 秒，采样至少 1.4 秒，
对比 A1–B1–B2–A2。每组两侧漂移均低于 1%。耗时单位为微秒。分配列是一次热恢复期间
通过分配器申请的次数和字节，包括恢复所需的其他元数据。

| 布局宽度 | 数据+校验 | 每分片字节 | 目标数 | A1 | B1 | B2 | A2 | 耗时变化 | 分配次数 | 申请字节 |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1,024 | 1020+4 | 64 | 1 | 174.658 | 173.575 | 174.691 | 174.625 | −0.29% | 6 → 5 | 60480 → 58432 |
| 16,384 | 16376+8 | 64 | 1 | 3719.794 | 3700.919 | 3700.967 | 3731.082 | −0.66% | 6 → 5 | 966720 → 933952 |
| 4,096 | 4088+8 | 64 | 2 | 829.488 | 825.152 | 830.041 | 835.668 | −0.60% | 7 → 7 | 241792 → 234112 |
| 16,384 | 16376+8 | 64 | 2 | 3811.709 | 3761.692 | 3763.396 | 3789.188 | −1.00% | 7 → 7 | 966784 → 936064 |
| 1,024 | 1016+8 | 128 | 2 | 196.538 | 195.057 | 195.030 | 197.266 | −0.94% | 7 → 6 | 60672 → 58624 |
| 256 | 240+16 | 4,096 | 1 | 359.519 | 360.479 | 359.792 | 360.850 | −0.01% | 5 → 5 | 18688 → 18688 |
| 1,024 | 1016+8 | 128 | 4（不剪枝） | 300.678 | 300.087 | 300.065 | 301.171 | −0.28% | 8 → 8 | 58880 → 58880 |

宽度 16,384 时，单目标每次少申请 32 KiB，双目标少申请 30 KiB。
表中堆分配字节为累积请求量。

### 宽布局恢复的堆暂存

通过通用 `ReconstructShard` 入口恢复时，堆暂存只持有请求目标的缓冲区和原始下标。
恢复先完成解码，再按分片下标发布。较晚的目标若拒绝初始化，先前发布的分片保留正确字节。
未请求的擦除仍参与定位，且保持缺失状态。诊断视图也使用原始下标。

在 macOS ARM64 上以 release、`simd-accel`、单线程对比 `1486b773`。
每个进程预热 0.8 秒、采样至少 1.4 秒。恢复复用已预热的同一计划和调用方的 `ShardSlot`。
A1–B1–B2–A2 每组两侧漂移均低于 1%。耗时单位为微秒。
分配列为一次热恢复的累计堆请求次数与字节，包含其他临时元数据。

| 布局宽度 | 数据+校验 | 每分片字节 | 目标数 | A1 | B1 | B2 | A2 | 耗时变化 | 分配次数 | 申请字节 |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1,024 | 1020+4 | 64 | 1 | 170.578 | 170.550 | 171.780 | 171.576 | +0.05% | 5 → 4 | 58432 → 33856 |
| 16,384 | 16376+8 | 64 | 1 | 3649.864 | 3659.056 | 3666.701 | 3674.501 | +0.02% | 5 → 4 | 933952 → 540736 |
| 4,096 | 4088+8 | 64 | 2 | 815.406 | 815.882 | 817.496 | 818.284 | −0.02% | 7 → 6 | 234112 → 135808 |
| 16,384 | 16376+8 | 64 | 2 | 3733.947 | 3744.774 | 3738.728 | 3740.803 | +0.12% | 7 → 6 | 936064 → 542848 |
| 1,024 | 1016+8 | 128 | 2 | 193.881 | 193.306 | 193.729 | 194.427 | −0.33% | 6 → 5 | 58624 → 34048 |
| 1,024 | 1016+8 | 128 | 4 | 298.356 | 298.300 | 298.542 | 298.219 | +0.04% | 8 → 7 | 58880 → 34304 |
| 32 | 24+8 | 64 | 1 | 4.104 | 4.140 | 4.117 | 4.116 | +0.45% | 1 → 1 | 64 → 64 |

宽度 16,384 的两个用例每次都少一次分配，并少申请 384 KiB。
32 宽度对照的分配次数和字节一致。

### Leopard 紧凑输出视图

GF8 和 GF16 解码只接收请求分片的下标和可写视图。未请求的擦除仍在存在掩码中，
并参与错误定位。串行与 Rayon 并行恢复沿用同一目标顺序。校验再生在写入时仍使用
原始校验行位置。通用暂存的顺序发布和 Option 入口的回滚规则保持一致。

本机 macOS ARM64、release、`simd-accel`、单工作线程，和 `24f38b31` 对照。
每个进程预热 0.8 秒、采样至少 1.4 秒，重复同一擦除模式，复用调用方 `ShardSlot`。
A1–B1–B2–A2 的两侧重复漂移均在 2% 以内。耗时单位为微秒，分配列为一次热恢复的
累积堆请求次数和字节。

| 布局宽度 | 数据+校验 | 每分片字节 | 目标数 | A1 | B1 | B2 | A2 | 耗时变化 | 分配次数 | 申请字节 |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1,024 | 1020+4 | 64 | 1 | 170.132 | 169.907 | 169.956 | 171.417 | −0.49% | 4 → 3 | 33856 → 17472 |
| 16,384 | 16376+8 | 64 | 1 | 3663.281 | 3627.806 | 3625.359 | 3675.220 | −1.16% | 4 → 3 | 540736 → 278592 |
| 4,096 | 4088+8 | 64 | 2 | 816.956 | 807.778 | 816.594 | 818.244 | −0.66% | 6 → 5 | 135808 → 70272 |
| 16,384 | 16376+8 | 64 | 2 | 3744.957 | 3694.293 | 3698.328 | 3741.536 | −1.25% | 6 → 5 | 542848 → 280704 |
| 1,024 | 1016+8 | 128 | 2 | 193.495 | 195.315 | 191.624 | 193.845 | −0.10% | 5 → 4 | 34048 → 17664 |
| 1,024 | 1016+8 | 128 | 4 | 298.945 | 296.351 | 296.891 | 298.461 | −0.70% | 7 → 6 | 34304 → 17920 |
| 32 | 24+8 | 64 | 1 | 4.165 | 4.071 | 4.048 | 4.127 | −2.09% | 1 → 1 | 64 → 64 |

宽度 16,384 时，单目标和双目标均少一次堆分配、少申请 256 KiB。

---

> 文档日期：2026-09-16
> Rust 项目版本：8.0.3（MSRV 1.96）<br>
> Go 参考来源：`klauspost/reedsolomon` v1.14.2 / `af9e2b1`

---

## 目录

1. [总体结论](#1-总体结论)
2. [能力矩阵](#2-能力矩阵)
3. [Rust 已具备且有差异化优势的能力](#3-rust-已具备且有差异化优势的能力)
4. [Rust 相比 Go 仍有差距的部分](#4-rust-相比-go-仍有差距的部分)
5. [建议更新的对外表述](#5-建议更新的对外表述)
6. [后续优先级建议](#6-后续优先级建议)

---

## 1. 总体结论

基于当前 `rustfs-erasure-codec` 代码和 `klauspost/reedsolomon` 官方 README 的重新核查，可以得到下面几个结论：

1. Rust 版已经不再是“只具备 Classic 能力”的状态。
   当前主线已经具备：
   - Classic GF(2^8) / GF(2^16)
   - `decode_idx(...)` 渐进式恢复
   - `ShardByShard` 增量编码
   - Leopard GF8 / GF16 的编码、验证、重建主路径
   - block-based streaming API

2. 旧文档里“Rust 没有 stream API”“Leopard GF8 只有 prototype”“Leopard GF16 未实现”这几项结论都已经过时。

3. 当前真正的差距已经从“核心功能缺失”转移到“接口形态、平台覆盖和工程化细节”：
   - Go 的 `NewStream` 体系更成熟，配置项更完整
   - Go 默认 `New` 在 total shards > 256 时自动选择 Leopard GF16；Rust 默认保持 Classic，需要显式 `LeopardMode`
   - Go 在 `ppc64le`、`nopshufb`、生成式 SIMD 内核等方面仍有工程积累
   - Rust 在矩阵模式、自定义矩阵、WASM、`no_std`、运行时后端覆盖、低分配辅助 API 上有明显差异化
   - Rust 已补齐 Leopard shard combination 构造期 hardening、`decode_idx` Leopard family 拒绝，以及 `reconstruct_some` 的 DataShards 长度 required mask 兼容

---

## 2. 能力矩阵

### 2.1 总览

| 维度 | `klauspost/reedsolomon` (Go) | `rustfs-erasure-codec` (Rust) | 结论 |
|---|---|---|---|
| 语言/运行时 | Go | Rust 2024 / MSRV 1.96 | 不同技术路线 |
| 许可证 | MIT | MIT | 等价 |
| Classic GF(2^8) | ✅ | ✅ | 等价 |
| Classic GF(2^16) | ✅ | ✅ | 等价 |
| Leopard GF8 | ✅ | ✅ | 等价到主数据路径 |
| Leopard GF16 | ✅ | ✅ | Rust 已具备主数据路径 |
| Progressive decode | ✅ `DecodeIdx` | ✅ `decode_idx(...)` | 等价 |
| Streaming API | ✅ `NewStream()` 体系 | ✅ block-based stream API | Rust 已有，但接口形态更窄 |
| `no_std` | 不适用 | ✅ | Rust 优势 |
| WASM | 不适用 | ✅ | Rust 优势 |
| 自定义矩阵模式 | 固定/内部策略 | ✅ Vandermonde/Cauchy/JerasureLike/Custom | Rust 优势 |

### 2.2 核心内存内 API

| 功能 | Go | Rust | 备注 |
|---|---|---|---|
| 全量编码 | ✅ `Encode` | ✅ `encode` | 等价 |
| 分离编码 | — | ✅ `encode_sep` | Rust 额外提供 |
| 单 shard 增量编码 | ✅ `EncodeIdx` | ✅ `encode_single_sep` / `ShardByShard` | Rust 有更安全的状态式接口 |
| 校验 | ✅ `Verify` | ✅ `verify` | 等价 |
| 更新 parity | ✅ `Update` | ✅ `update` | Classic 路径等价 |
| 全量重建 | ✅ `Reconstruct` | ✅ `reconstruct` | 等价 |
| 仅数据重建 | ✅ `ReconstructData` | ✅ `reconstruct_data` | 等价 |
| 定向重建 | ✅ `ReconstructSome` | ✅ `reconstruct_some` | required mask 支持 DataShards 或 TotalShards 长度 |
| 渐进式解码 | ✅ `DecodeIdx` | ✅ `decode_idx` | Rust 当前为 Classic-only |
| Split/Join | ✅ | ✅ | 等价 |
| 对齐分配 | ✅ `AllocAligned` | ✅ `alloc_aligned*` / `AlignedShard` | 等价 |

### 2.3 Streaming API

| 维度 | Go | Rust | 结论 |
|---|---|---|---|
| 入口形式 | `NewStream(...)` | `galois_8::ReedSolomon::{encode,verify,reconstruct}_stream(...)` | Rust 已有功能，但不是独立 builder |
| 数据接口 | `[]io.Reader` / `[]io.Writer` | `Read` / `Write`，恢复使用独立 `Option<R>` / `Option<W>`，保留 Cursor 适配器 | Rust 更直接但更具体 |
| 块大小配置 | ✅ `WithStreamBlockSize` | ✅ `StreamOptions::with_block_size(...)` | 等价 |
| 并发流选项 | ✅ `WithConcurrentStreams` | 内部并行实现，无等价公开 option | Go 更成熟 |
| Leopard >256 stream | ❌ README 明确 GF16 stream 不支持 | `reconstruct_stream` 对 Leopard family 不支持 | 两边都有限制 |

### 2.4 Leopard 编解码器

| 维度 | Go | Rust | 结论 |
|---|---|---|---|
| Leopard GF8 encode | ✅ | ✅ | 等价 |
| Leopard GF8 verify | ✅ | ✅ | 等价 |
| Leopard GF8 reconstruct | ✅ | ✅ | 等价 |
| Leopard GF8 reconstruct_data / some | ✅ | ✅ | 等价 |
| Leopard GF8 classic-only API | `EncodeIdx` / `Update` 不支持 | `encode_single*` / `update` / `decode_idx` 不支持 | 一致 |
| Leopard GF16 encode | ✅ | ✅ | Rust 已支持 |
| Leopard GF16 verify | ✅ | ✅ | Rust 已支持 |
| Leopard GF16 reconstruct | ✅ | ✅ | Rust 已支持 |
| Leopard GF16 total shard scale | ✅ 到 65536 | ✅ 到 65536 | 等价 |
| Leopard shard combination | ✅ `leopardFits` 构造期拒绝不可承载组合 | ✅ 构造期拒绝不可承载组合 | 等价 |

### 2.5 SIMD / 平台优化

| 维度 | Go | Rust | 结论 |
|---|---|---|---|
| x86_64 SSSE3 | ✅ | ✅ | 等价 |
| x86_64 AVX2 | ✅ | ✅ | 等价 |
| x86_64 AVX-512 | ✅ | ✅ | 等价 |
| x86_64 GFNI | ✅ | ✅ | 等价 |
| ARM64 NEON | ✅ | ✅ | 等价 |
| ppc64le / VSX | ✅ README 明确有平台加速 | ✅ `simd-vsx` 后端存在，但公开验证材料较少 | Rust 工程证据仍偏弱 |
| 运行时后端覆盖 | 构建标签 / 运行时自动 | ✅ `RSE_BACKEND_OVERRIDE` | Rust 调试能力更强 |

---

## 3. Rust 已具备且有差异化优势的能力

### 3.1 矩阵模式与自定义矩阵

Rust 暴露了 `MatrixMode::{Vandermonde, Cauchy, JerasureLike, Custom}`，并支持
`with_custom_matrix(...)`。这是 Go README 当前没有对外突出暴露的能力。

### 3.2 低分配验证与重建辅助 API

Rust 当前公开了：

- `VerifyWorkspace`
- `ShardSlot<T>`
- `alloc_aligned_shards(...)`
- `ReedSolomon::alloc_aligned(...)`

这些能力对热点路径优化、缓存复用和调用端控制都更友好。

### 3.3 渐进式与定向恢复接口更显式

Rust 把这些能力更清晰地拆成独立 API：

- `decode_idx(...)`
- `reconstruct_some(...)`
- `ShardByShard`

相比只靠一个 `Extensions` 接口承载，Rust 的公开表面更容易做定向文档和性能治理。

### 3.4 `no_std` 与 WASM

这两项是 Go 路线天然不覆盖的：

- `no_std`
- WASM 子 crate

对于浏览器、嵌入式或需要统一 Rust 运行时的场景，Rust 版更有延展性。

---

> 2026-10-17 校准：统一格式身份、外部流恢复及组合测试已补全；WASM 真实生成绑定和隔离跨架构吞吐验收仍分别见 backlog #2852 / #2853。当前证据见[完成度核查](erasure-codec-completion-audit-2026-10-17.md)。

## 4. Rust 相比 Go 仍有差距的部分

### 4.1 Streaming API 的产品化程度

Rust 已经有 block-based stream API，但和 Go 的 `NewStream()` 体系相比，仍有几个现实差距：

- 没有独立的 stream encoder/decoder builder
- 没有公开对等的 `WithConcurrentStreams`
- `reconstruct_stream_from(...)` 已支持非 Seek 独立 reader/writer 和明确缺失标记；旧 `reconstruct_stream(...)` 保留 `Cursor<Vec<u8>>` 合同
- Leopard family 的流式重建限制需要更显眼的公开文档

结论：
不是“没有 stream API”，而是“已有 stream API，但工程包装层还弱于 Go”。

### 4.2 对外文档与代码状态曾长期漂移

当前仓库的一个真实问题不是代码落后，而是文档曾落后：

- Leopard GF8 / GF16 能力边界
- stream API 是否存在
- crate 版本号
- 与 Go 的差异判断

这会直接影响对外认知，比单个函数缺失更容易误导用户。

### 4.3 平台覆盖的公开证据不对称

Go README 明确给出了：

- ARM64 NEON
- ppc64le 性能说明
- `nopshufb` 合规/构建标签说明

Rust 代码里虽然已经有：

- `simd-vsx`
- runtime backend metadata
- 多 ISA feature flag

但公开材料、基准证据和用户指南还不如 Go 成熟。

### 4.4 构建与发布治理

Go 项目当前在 upstream README 中把：

- 安装方式
- stream API 限制
- Leopard 模式限制
- 构建标签风险

都写得很集中。

Rust 仓库最近已经改善很多，但在“平台限制 + 发布面说明 + 合规提示”的聚合表达上仍可继续收敛。

---

## 5. 建议更新的对外表述

建议以后统一使用下面这组判断，避免再次回到旧文档状态：

1. 不再写“Rust 没有 stream API”。
   应改成：
   “Rust 已提供 block-based streaming API，但当前接口形态和工程包装层仍弱于 Go 的 `NewStream()` 体系。”

2. 不再写“Leopard GF8 仅 prototype / 仅编码”。
   应改成：
   “Rust 已支持 Leopard GF8 的编码、验证和重建主路径；Classic-only API 仍不适用于 Leopard family。”

3. 不再写“Leopard GF16 未实现”。
   应改成：
   “Rust 已支持 Leopard GF16 的编码、验证和重建主路径，但对外文档、流式限制说明和平台验证材料仍需补强。”

4. 不再把 Go 版说成“全面领先”。
   更准确的说法是：
   “Go 在 stream builder、平台公开材料和工程成熟度上仍更完整；Rust 在矩阵模式、低分配辅助 API、WASM、`no_std` 和运行时后端可控性上有明显差异化优势。”

---

## 6. 后续优先级建议

### P0

- 把 README、设计文档、对比文档里的 Leopard / stream 口径完全统一
- 为 streaming API 补一份专门的 public-facing guide，明确：
  - 适用 codec
  - 适用 shard family
  - Leopard family 的限制
  - `Cursor<Vec<u8>>` 语义

### P1

- 为 `simd-vsx` / powerpc64 路径补公开验证材料
- 在基准文档中加入和 Go 的等配置对照模板
- 明确 GFNI 自动选路与 override 的对外行为说明

### P2

- 评估是否要补一个更接近 Go `NewStream()` 体验的 stream builder
- 评估是否需要额外公开 `with_max_parallel_jobs(...)` 风格的 builder 入口，减少环境变量依赖

---

## 附录：简表

| 结论项 | 当前判断 |
|---|---|
| Rust 是否仍缺失 stream API | 否，已具备，但包装层较弱 |
| Rust Leopard GF8 是否仍是 prototype-only | 否，主数据路径已支持 |
| Rust Leopard GF16 是否仍未实现 | 否，主数据路径已支持 |
| Go 当前最明显领先点 | stream builder 体系、平台公开材料、工程成熟度 |
| Rust 当前最明显领先点 | 矩阵模式、自定义矩阵、低分配辅助 API、WASM、`no_std`、运行时后端覆盖 |
