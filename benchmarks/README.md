# Repository evidence catalog

These archives stay in GitHub and are excluded from the published codec crate.
The WASM Rust crate also excludes repository JSON, TypeScript and browser tests;
its separate npm build still uses those files in the repository.
New runs write under ignored `target/`; archive them only with source, workload,
environment and raw-observation provenance. A saved JSON file or a successful
syntax audit does not by itself qualify a performance claim.

The [GF16 recovery table work-count diagnostic](recovery-table-work/2026-10-28/)
contains a source-bound test-only patch and functional counts; it contains no
timing or release-acceptance evidence.

The [dual-architecture GF8 screen](gf8-isa/2026-12-19/) retains two raw
captures per machine and a checksum list. See the [experiment record](../docs/gf8-isa-acceptance-2026-12-19.md)
for the worker, compiler, environment, refused cases and replay commands.

The [native follow-up](gf8-isa/2026-12-19-native/) includes two ISA runs,
same-buffer and parallel diagnostics, and the seven-case Criterion records
per architecture. The [runbook](../docs/gf8-native-2026-12-19.md) explains
the separate version and execution-mode comparisons.

[Classic GF8 verification controls](gf8-verify-opt/2026-12-19/) retain the
initial and revised runs separately, including verification, aligned and
misaligned slice operations, exchanged output buffers and process counters.
See [replay instructions and the dispatch correction](../docs/verify-opt-controls.md).

Selected historical JSON archives are listed below. Run the audit for the current inventory.

| Directory | JSON files | Contents |
| --- | ---: | --- |
| [aarch64-darwin](aarch64-darwin/) | 2 | Historical ARM64 smoke results |
| [decode-idx](decode-idx/) | 1 | Decode workspace evaluation |
| [hotpath-review](hotpath-review/) | 9 | Raw observations, resource counts and descriptive stacks |
| [incremental-update](incremental-update/) | 16 | Incremental-update functional/resource review evidence |
| [recovery-paths](recovery-paths/) | 521 | Recovery comparisons, complete phase-local Criterion records and qualification/refusal summaries |
| [release-compatibility](release-compatibility/) | 3 | Native functional/resource comparison evidence |
| [small-file](small-file/) | 6 | Historical small-file case matrices |
| [stream-path](stream-path/) | 0 | Historical stream evidence retained in other formats |
| [x86_64-simd](x86_64-simd/) | 12 | Machine summaries, run metadata and raw benchmark arrays |

The shared benchmark contract in `xtask/contracts/benchmark.json` is compiled
into the Rust replay tools. It is separate from codec runtime inputs.

```bash
cargo xtask audit-json
cargo xtask audit-package
cargo xtask summarize-simd --summary
```

The audit includes tracked files and non-ignored untracked files, skips deleted
worktree paths, validates JSON strictly and lists byte-identical groups. Existing
phase-local copies and digest-bound paths remain intact: identical Criterion
metadata in different phases is expected, and later reviews can deliberately
retain independent resource-report copies. Do not rewrite or move these files
without updating and revalidating their manifests and report links.

For interpretation and validation boundaries, use the
[performance index](../docs/README-performance-index.md) and
[tooling migration record](../xtask/README.md). Archived failed campaigns remain
failed; the native gates do not promote them to current release evidence.
