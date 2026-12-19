# Performance Index

The [repository evidence catalog](../benchmarks/README.md) describes JSON
retention, directory purposes and the boundary between GitHub archives and the
published crate. Use `cargo xtask audit-json` to refresh the file inventory.

## Current Useful References

- [Optimized verification and SIMD placement controls](verify-opt-controls.md)

- [Native compilation, Classic API scaling and same-buffer GF8 controls](gf8-native-2026-12-19.md)

- [GF8 backend acceptance on Linux x86_64 and AArch64](gf8-isa-acceptance-2026-12-19.md)

- [Streaming compact JSON digests](compact-json-hash-2026-10-27.md)

- [Shared statistical model ownership](statistical-model-ownership-2026-10-27.md)

- [Collector single execution ledger](collector-execution-ledger-2026-10-27.md)

- [Collector observation and journal ownership](collector-context-ownership-2026-10-27.md)

- [Streaming file and source fingerprints](fingerprint-streaming-2026-10-27.md)

- [Frozen input ownership by consumer](frozen-load-lifecycle-2026-10-27.md)

- [Collector bound digest reuse](collector-digest-reuse-2026-10-27.md)

- [Digest-only Snapshot binding with reusable scratch](snapshot-opaque-verification-2026-10-26.md)

- [Streaming original member revalidation](snapshot-streaming-revalidation-2026-10-26.md)

- [Collector streaming artifact scans](collector-streaming-scan-follow-up-2026-10-26.md)

- [Collector native admission and stage budgets](collector-admission-follow-up-2026-10-26.md)

- [Supervised plan statistical collector](plan-collector-follow-up-2026-10-26.md)

- [Plan execution bindings and resource preflight](plan-execution-follow-up-2026-10-26.md)

- [Plan statistical input protocol](plan-statistical-inputs-follow-up-2026-10-26.md)

- [Continuous functional plan campaign](plan-campaign-follow-up-2026-10-26.md)

- [Frozen plan benchmark functional stages](frozen-plan-capture-follow-up-2026-10-26.md)
  - Git-bound builds, complete raw-stage replay, refusal controls and pending timing prerequisites
- [Classic plan lifecycle benchmark](reconstruct-plan-benchmark-2026-10-26.md)
  - shared shape catalog, retained owners, functional-only validation and controlled timing prerequisites
- [Interrupted full campaign and independent A2 follow-up](independent-a2-followup-2026-10-26.md)
  - complete case diagnostics, repeat/width refusals, source binding and remaining gates
- `docs/main-vs-origin-main-performance-2026-05-28.md`
  - baseline commit vs current working tree on shared smoke operations
- `docs/ec-update-benchmark-results-2026-05-28.md`
  - current-tree `update` vs `encode` paired comparison
- `docs/task-10-classic-parity-update-api.md`
  - implementation status and benchmark summary for `update`
- `docs/task-12-reconstruct-plan-unification.md`
  - specialized reconstruct planner consolidation status
- `docs/stream-path-performance-optimization-v2-plan-2026-06-28.md`
  - stream path v2 analysis, implementation phases, and risk controls
- `benchmarks/stream-path/2026-06-28-cooldown/README.md`
  - archived stream path baseline/current artifacts and cooldown validation summary
- `docs/benchmark-methodology.md`
  - stream benchmark commands, artifact schema, cooldown protocol, and optional release gate
- `docs/release-7.0.1-checklist.md`
  - 7.0.1 release checklist for stream path benchmark governance and release gates
- `docs/release-7.0.2-checklist.md`
  - 7.0.2 release checklist for streaming-path correctness and robustness hardening
