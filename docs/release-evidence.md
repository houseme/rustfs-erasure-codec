# Controlled release evidence

Publication update (2026-11-13): the maintainer selected functional and
compatibility acceptance for the 9.1.0 publication. This document records the
controlled performance-evidence procedure, which remains a separate workstream.
[9.1.0 publication record](release-9.1.0-publication-2026-11-13.md)

Release 9.1.0 uses published **9.0.0** (`9891dbe4cfc0b8aaf46b1011bfe9d8de334b51b6`)
as its baseline. No accepted snapshot has been configured merely by adding this
workflow. Ordinary CI and mocked tooling tests do not establish performance.

For a short dual-architecture check, use the [GF8 instruction-set screen](benchmark-methodology.md#native-gf8-instruction-set-screen).
Its portable raw records and repeat reports have separate schemas. They cannot
replace the complete campaign or its isolation and layout evidence.

The current native controller and worker use protocol 15. Version references
below identify when individual workload/observation contracts were introduced;
protocol 15 retains them and declares the uniform duration policy before
calibration for all 126 cases and paired layouts. Replay uses the protocol and
renderer bound to the frozen source; do not relabel older captures as protocol 15.

## Complete diagnostic collection

When the objective is to collect the entire campaign before analyzing failures,
use the explicit diagnostic mode. It calibrates both sources, freezes common
counts, runs all 126 cases in A1/B1/B2/A2, then all four paired-layout phases.
Wide distributions, short measurement windows, repeat drift and regression
failures are recorded without skipping later statistical checks or layouts.
Original worker loops, durations, three warmups and nine samples remain intact.

```bash
cargo run --locked --manifest-path candidate/xtask/Cargo.toml --package xtask -- release-evidence diagnose-complete \
  --baseline /test/baseline --candidate /test/candidate \
  --output /test/new-complete-diagnostic \
  --isolation-cgroup /sys/fs/cgroup/reserved-release

cargo run --locked --manifest-path candidate/xtask/Cargo.toml --package xtask -- release-evidence verify-diagnostic \
  --manifest /test/new-complete-diagnostic/diagnostic-manifest.json \
  --repository /test/candidate --report /test/new-diagnostic-replay.json
```

Replay computes all 504 profile distributions, 252 profile repeat checks, 16
in-process regression checks and 504 unqualified metric comparisons. The checks
use the shared native benchmark/hotspot implementations and retain each result's
exit-code and stdout/stderr contract; they do not launch separate checker programs. Layout
analysis retains all 256 cell distributions, 256 within/cross-phase repeats and
256 unqualified comparisons, including regression indicators when quality fails.
Every raw observation and failed check remains available for cause analysis.
The digest-bound `worker-journal.jsonl` records parent monotonic/UTC invocation
boundaries and outcomes for every calibration batch and phase worker. Replay
checks the complete order against the original records; these timestamps are
outer worker bounds, not invented inner-API timestamps or timing normalization.
Source/lock/harness identity, complete observation order, data integrity, resource
ownership and process failure checks remain explicit errors; no missing rows or
invalid numeric values are invented to complete a report.

Output uses `complete-campaign-diagnostic-v1`, `diagnostic-manifest.json` and
`release_approval=false`; the normal `verify` and `materialize` commands refuse
it even when every original threshold passes. `capture`, `qualify-baseline` and
normal paired-layout acceptance keep their existing early-refusal behavior.
The diagnostic report includes every original failure and descriptive ratio,
with `candidate_attribution=null`. Complete diagnostic collection is not a
successful publication preflight. Run only in a new directory and retain the
frozen source, private resource guard and original journals throughout.

## Publish independent acknowledgement receipts atomically

When a private resource owner waits for an independently verified archive ACK,
file existence must mean the complete receipt is available. Upload to a unique
temporary file in the destination directory; validate its complete JSON and
matching archive digest, sync the file, then atomically rename it to the final
ACK path and sync the directory where supported. Do not stream an upload into
the final filename while a reader polls it.

An incomplete or mismatched receipt remains a real finalization error. Preserve
the original error/fence, archive and raw results; verify the exact failed owner
and original state before explicit self-recovery. Do not relax strict JSON,
re-run codec work, treat the error as a statistical refusal, or take over another
owner. The [native batching review](gfni-batched-native-review-2026-10-24.md#shared-resources-and-independently-verified-finalization)
records one completed case and its independent recovery checks. This is private
resource handoff guidance, not a new codec performance or publication threshold.

## Collect on the controlled Linux x86_64 environment

Use fresh, clean Git checkouts of the baseline and the final candidate; keep the
baseline commit available in the candidate repository. Finish candidate changes
before collecting: evidence binds the **entire candidate tree**, lockfile and
benchmark harness. An unchanged tree after a rebase merge is accepted; code,
configuration or documentation changes produce a different tree and require new
evidence. The recorded measured commit and verified current commit remain separate.

Reserve an exclusive cgroup v2 CPU partition and launch the collector inside it.
Audit ownership before reserving resources, monitor the reservation during capture,
and restore the partition/controller state afterwards. Do not stop existing
workloads. The collector checks its partition and affinity, exclusive CPU set and
absence of other workloads, before/after measurement. VM partition isolation does
not establish physical-host exclusivity. Keep the launcher, telemetry and original
logs in private experiment storage.

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo run --locked --manifest-path candidate/xtask/Cargo.toml --package xtask -- release-evidence capture \
  --baseline /test/baseline --candidate /test/candidate \
  --output /test/new-campaign --isolation-cgroup /sys/fs/cgroup/reserved-release
```

The collector builds the same external integration test against each unmodified
codec using the original benchmark functions and writers. Generated overlay files
are untracked test inputs, recorded through the renderer and normalized overlay
digests; neither release's production code nor original benchmark files are
edited. The stream adapter corrects one explicit fixture constructor on both sources:
cloning an empty `Vec::with_capacity` discards its reservation. Every parity writer
now receives an independent reservation; these allocations remain inside each
original timed iteration. The original benchmark files stay untouched for source
comparison. This output policy was introduced in protocol 7 and is retained by
protocol 15; earlier policies require new calibration and cannot be mixed with
the corrected workload. This fixture fix
is not a production algorithm change or an attributed speedup.

The external adapter excludes one-time fixture preparation from the
small-file and stream timers on both versions, with a checked reversible transform
that preserves all loop bodies and per-iteration allocations. Smoke keeps its
original per-iteration workload; hotspots keep their original inner recovery
intervals. Timing scopes are recorded, so the older cohort is not quantitatively
comparable to these new summaries. The candidate tree binds the committed renderer/templates. Both use
locked release builds, `std simd-accel`, no instrumentation, four Rayon workers,
a four-job policy and empty RUSTFLAGS. The context also binds libc name/version, the OS base page size,
and all inherited `MALLOC_*`, `GLIBC_TUNABLES` and `LD_*` allocator/loader controls.
These must be present and identical in every phase and the final context. An
allocator policy change requires a new complete campaign and calibration.
Builds and workers explicitly use each source checkout's own `target` directory,
including the paired-layout supplement. An inherited shared `CARGO_TARGET_DIR`
cannot mix generated build outputs across sources. The native dual-version check
uses a real isolated baseline checkout so deferred Git provenance also remains valid.

Every case is calibrated on both releases before A1. Calibration targets at least
2 s wall time and 100 ms timed work, with bounded increasing iterations. For each
proposed count, calibration retains the same three warmups and nine probes used
for measurement. All nine probes must meet both duration targets before the
count is frozen. Any short probe increases the count and restarts the full warmup
schedule. Calibration is bounded to 12 batches / 144 records per case, and every
observation is retained. The native Rust controller chooses counts; the separate
Rust worker executes one fixed schedule and receives the same scalar case/count
inputs in both modes. Frozen-table parsing and adaptive selection stay in the controller,
so no previous-count state or measurement-only count map changes the worker heap. This avoids freezing a count from cold probes that
precede the actual measurement warmup schedule. Allocation state may still change
between separate invocations; every formal sample must pass its own interval
check. The larger
iteration count for each case is frozen for **both releases and every phase**.
Each proposed calibration count and each measurement case runs in a fresh test process, in a fixed
lexicographic case order. This prevents another case from seeding its allocator
arenas or worker-pool state. The per-case isolation contract introduced in
protocol 7 and retained by protocol 15 records `isolated_case=true` on every
observation; missing/false markers are rejected. Every phase performs exactly
three warmup invocations at the frozen count, then collects exactly nine samples.
Basic scheduling snapshots retain numeric counters instead of formatted heap
strings. Extended process observation remains diagnostic-only and may affect
allocation state; release qualification uses basic telemetry.
Protocol 13 retains the protocol-9/10/12 caller contract: one codec and caller source fixture for all 88 small-file and
15 stream cases for the complete worker; buffered verify also retains caller
scratch. Caller buffers precede codec construction and encoding setup. The shared
inner loops are extracted from the unchanged benchmark sources, preserving timed
per-iteration clones, missing-output allocation and I/O. Verification booleans are
observed. Codec caches now live for the worker; this explicit workload change
requires new calibration and measurements.

Fixed storage records source/scratch lengths, capacities and offsets modulo 64,
4096 and the actual OS base page size, with full pointer identity checked privately
outside the inner timer. Every record also requires the actual call entry, output
policy and missing/required masks. Layouts must stay stable within a worker and
match final calibration and all four phases. API/policy mismatch fails closed.
The controller supplies the page size from sysconf; inconsistent or missing page
metadata is rejected. Base-page offsets do not assert physical/huge-page placement.
Dynamic destination/internal-scratch offsets remain explicitly untracked.
Protocol 12 extends worker-lived codec preparation and mandatory API/output policy,
mask, seed and source-lifetime contracts to all 126 cases. Smoke retains its
per-iteration source generation and timer. Hotspot borrows a worker-seeded SmallRng
for its original per-byte fill loop; inputs are generated/encoded each iteration,
with all original clones, missing outputs and inner recovery timers. Bounded
metadata records generated-byte consumption and two non-consuming RNG preview
words before/after each observation. Verification rejects missing/wrong contracts,
input resets and calibration/four-phase input mismatches. Real native baseline
and candidate checks compare prefix bytes and all 23 changed workers' input traces
using their own lockfiles; these are correctness checks, never performance approval.
This explicit workload change requires a fresh complete campaign. It does not
identify the cause of historical ordinary-encode drift. See the complete [caller fixture
contract](release-caller-fixtures.md) for this scope and its limits.

Hotspot result pattern metadata stays in bounded inline storage until deferred
export, instead of retaining new Strings between observations. Its labels match
the actual original formatter; a separate executable checks zero Rust heap
activity for construction/formatting. Hotspot random preparation changes explicitly in protocol 12; recovery intervals
remain unchanged. Earlier observer protocols cannot approve protocol 13.
Protocol 11 removes the unused diagnostic template from the formal sampler overlay
and its implementation digest; layout tests now use one separate diagnostic fixture.
The full-profile operation loops and limits are unchanged. Fresh source-bound
evidence is required for the changed renderer; earlier captures stay historical.

Protocol 13 also fixes formal measuring-thread placement. Both calibration and
measurement construct the codec on the complete reservation, initialize the global
Rayon pool there and verify every worker's inherited CPU mask, then pin only the
measuring TID to the minimum reserved CPU. Pool workers are checked again after the
pin; lazy pool creation on a single inherited CPU is prohibited. Actual measuring
thread affinity is checked with bounded stack reads before/after each timer.
Records require the measuring CPU, constructor budget, four-worker pool width and
successful affinity checks. These must match final calibration and all phases;
endpoints merely belonging to an eight-CPU reservation no longer suffice. The
103-case inventory uses this same worker preparation without pinning its controller
before construction. One-time taskset/affinity preparation is outside timers;
per-observation affinity checks use no Rust heap storage. Non-Linux native checks
may emit null placement and never qualify as formal Linux evidence.

This changes preparation and observer work, requiring fresh full calibration and
evidence. It closes a known comparability gap, but earlier same-buffer, fixed-CPU
controls still drifted. It does not prove the remaining service-time cause or
performance acceptance. See the [hot-path review](hotpath-service-time-review-2026-10-19.md).

The structural inventory checks all 103 retained caller cases in A1/B1/B2/A2 order
against both sources before performance capture:

```bash
cargo run --locked --manifest-path candidate/xtask/Cargo.toml --package xtask -- diagnose-fixture-layout \
  --tool /test/candidate --baseline /test/baseline --candidate /test/candidate \
  --output /test/new-fixture-inventory \
  --isolation-cgroup /sys/fs/cgroup/reserved-release
```

It compares same-version and cross-version layouts, including capacity and base
page metadata. Its one-iteration workers retain the full warmup/sample schedule
for structural inspection only; they do not meet release-duration qualification.
Every mismatch is retained and the report always has `release_approval=false` and
no candidate performance attribution. Both sources must remain clean and use the
same external harness. A failed or interrupted worker preserves its completed
sample/timing journals and the controller removes only its generated inputs.
The inventory is a separate diagnostic schema and cannot replace calibration or
any of the original full release cases.

Formal capture now orchestrates the layout supplement automatically, after the
entire original profile campaign passes its quality, repeat and regression gates.
The collector itself must be clean and match the frozen candidate tree/lock;
this is checked before builds or calibration, so a different tool checkout cannot
spend a campaign collecting evidence that release verification would reject.
It closes both formal overlays before starting the existing layout collector.
The supplement uses one count frozen from the maximum of the two releases' common
calibrated `verify_with_buffer:4:2:1024` and `verify_with_buffer:4:2:4096` counts.
No layout is selected or silently retried. A failed original campaign never spends
time collecting a supplement that could not approve release.

The existing layout tool also supports an independent **A1/B1/B2/A2** supplement
for all 16 combinations of source/scratch offsets `0/16/32/48`, at 1KiB and 4KiB.
Every phase runs the complete forward and reverse grid with the same backing
buffers per length. The buffers align to `max(actual OS base page size, 4096)`
before applying the selected offset, so both page and cache-line offsets match
across processes. This controls virtual offsets, not physical/huge-page placement.
The original Vec release cases retain their original API and allocation policies.

```bash
# Choose one bounded iteration count before starting; it is identical for every
# layout and phase. There is no retry, adaptive cell selection or pooled summary.
cargo run --locked --manifest-path candidate/xtask/Cargo.toml --package xtask -- diagnose-verify-layout \
  --baseline /test/baseline --candidate /test/candidate \
  --iterations 262144 --output /test/new-layout-pair \
  --isolation-cgroup /sys/fs/cgroup/reserved-release

# Recompute every result from the source-bound raw records and numeric journals.
cargo run --locked --manifest-path candidate/xtask/Cargo.toml --package xtask -- diagnose-verify-layout \
  --verify /test/new-layout-pair --candidate /test/candidate

# The single-source mode remains available for within-version diagnosis.
cargo run --locked --manifest-path candidate/xtask/Cargo.toml --package xtask -- diagnose-verify-layout \
  --repository /test/baseline --output /test/new-layout-diagnostic \
  --isolation-cgroup /sys/fs/cgroup/reserved-release
```

A complete pair contains **3,072 observations** (768 warmups and 2,304 measured
samples), keeping each length, offset pair and pass separate. Each measured
protocol-15 loop must reach at least 1 s wall time; its wall and timed interval are
the same complete verify loop, so it also satisfies the 40 ms timed-work minimum.
The central distribution width must be at most 10%. Forward/reverse repeats and
A1/A2, B1/B2 repeats must stay within 5%; each of the four candidate/baseline comparisons must satisfy the existing
buffered-verify 12% latency regression limit in every cell. Ratios are withheld
when any quality check fails; a single regressing cell fails the supplement.
A failed complete phase retains all rows and stops later phases. No failure is
filtered or silently retried; the predeclared count can be insufficient, in which
case the attempt is retained and rejected.

The controller pins its worker process to one reserved CPU before codec
construction; the worker checks the actual thread affinity before and after the
grid. Raw records bind backend, features, target and actual page offsets. Per-phase
provenance binds source tree/lock, tool/template/renderer digests, compiler, CPU,
allocator settings and exclusive resource context. A manifest hashes each phase's
provenance, samples and raw journal. Replay rejects missing/reordered observations,
wrong source/context/layout, modified members, symlinks and journal disagreement.
The controller reaps its owned worker on handled cancellation before removing
exactly owned overlay inputs; modified inputs are retained for inspection.

`layout_gate_passed=true` approves only this slice supplement. Every report keeps
`release_approval=false`: this schema cannot replace any of the original 126
Vec/stream/hotspot cases or the strict release manifest. Schema 3 requires the
supplement at `layout-pair/manifest.json`, binds its digest, and independently
checks its source identities, complete resource context, frozen count and native
backend/features/target against the corresponding original cases. Only both
validated components can produce a complete release success report or stage
preflight inputs. No real passing paired
capture is claimed merely by adding the runner or testing it. The remaining
[layout acceptance task](https://github.com/rustfs/backlog/issues/2897) still needs
comparable evidence for dynamic paths, real per-layout results, a fresh complete
9.0.0/candidate ABBA and positive strict preflight. Historical failures retain their
original schemas/protocols and remain available for audit.

`--check` runs native guard/page-offset correctness tests. On Linux it also executes
the real pinned worker at one iteration and validates its entire JSON grid. This
is a short correctness self-check, not calibration or performance acceptance.

The original Git queries and JSON/CSV exporters run after the entire fixed kernel,
so their allocations, output-file writes and child processes do not seed the
next observation. A mode-independent `RSE_TIMING` journal preserves completed
timing observations if a process is interrupted; original rows are exported for
all completed observations before a workload panic is rethrown. The controller
writes source/protocol/context provenance before calibration, so an interrupted
attempt retains its source binding even without a final manifest.
All three warmups are retained, and none of the nine samples can be replaced or
silently retried. All pilot,
warmup and sample exports are retained. Under protocol 15, each sample needs at
least 1 s wall time and 40 ms timed work; its interval must agree with the original
raw metric. These floors apply uniformly to all 126 cases and paired layouts.
The [shared duration constants](../scripts/release-sampling/service_window.rs)
also define the calibration targets of 2 s wall time and 100 ms timed work.
Historical captures retain their original source-bound protocol and limits.
The summary must be the actual median of the nine samples. The width between
the second and eighth sorted samples may not exceed 10% of the median; all nine
samples remain in the evidence, including extremes. This distribution gate is
additional to the unchanged 5% A1/A2 and B1/B2 drift limits and existing regression
thresholds. It does not assume that sequential samples are independent.

| Profile | Cases per phase |
|---|---:|
| Smoke, extended | 15 |
| Small files, fast | 88 |
| Reconstruction hotspots | 8 |
| Streams, fast, auto I/O | 15 |

The main test thread records CPU IDs and scheduling run/wait/switch counters
before and after each invocation. These observations help diagnose migrations
and scheduling delay; they do not establish physical-host exclusivity or observe
every Rayon worker. Fixed 10-second cooling intervals precede each complete
A1/B1/B2/A2 phase.

No case filter is accepted. Both A and B repeat drift must be at most 5% for every
case; all four A/B pairings must also pass the existing per-operation regression
thresholds. Failed runs preserve raw results and a failure report, withhold
candidate attribution, and cannot be used for release. Do not retry selected cases
or raise thresholds to obtain approval. The historical rejected 66-case campaign
remains rejected; this is a separate whole-release cohort. Different dependency
locks are recorded as part of comparing releases, so results cannot attribute a
change to one optimization.

## Publish a data snapshot after acceptance

First run `verify` on the final candidate and inspect the successful report:

```bash
cargo run --locked --manifest-path candidate/xtask/Cargo.toml --package xtask -- release-evidence verify \
  --repository candidate --manifest /test/new-campaign/manifest.json \
  --report /test/verified-report.json
```

Create a separate data-only Git branch in the same repository. Its
`release-evidence/` directory must contain the accepted `manifest.json` and the
sixteen summary JSON members plus every declared per-profile sample and
calibration JSON (`A1/`, `B1/`, `B2/`, `A2/`, `calibration-baseline/`,
`calibration-candidate/`). Copy only these declared files, never raw logs, local paths, credentials, host/process inventories or
executable hashes. Commit and push it, then set repository variable
`RSE_RELEASE_EVIDENCE_REF` to its full 40-character commit. A branch name, URL or
runner-local path is not an evidence reference. The source tree is not modified
by this data snapshot.

Checks bind 9.0.0's source, candidate tree, lockfile, unchanged benchmark harness,
compiler, CPU/resource context, backend, features, profile and I/O metadata. Every
file is bounded, digest-checked and required to match the complete profile
catalog. Schema 1 smoke omits its profile label; the manifest settings, complete
15-case catalog and exact exported iteration count bind its extended profile.
Empty, duplicate, missing, extra, malformed, non-finite, self-comparison
or incompatible data fails closed. The snapshot is trusted maintainer-supplied
measurement evidence; hashes detect changes, not fraudulent measurements.

## Independent performance acceptance

```bash
gh workflow run performance-acceptance.yml --ref <candidate-branch> \
  -f evidence_ref=<full-data-commit>
```

This manual workflow requires a complete, immutable data snapshot. It validates
the source and measured data, then runs the strict release profile, including
backend consistency, SIMD overrides and regression replay. Missing evidence or
a failed threshold fails this workflow. It has no registry upload step.
The weekly schedule exercises the sampler and storage diagnostics only.
It does not grant performance acceptance.

The [default publication workflow](../.github/workflows/release.yml) requires
[functional and compatibility acceptance](../.github/workflows/ci.yml).
Run `gh workflow run ci.yml --ref main -f release_tag=9.3.0` to rehearse.
Only a tag push can publish to crates.io. The release does not require
`RSE_RELEASE_EVIDENCE_REF`. Neither successful publication nor a short benchmark
campaign qualifies the controlled performance profile.

Local `VALIDATION_PROFILE=release` also accepts `RSE_RELEASE_EVIDENCE=<manifest>`.
Existing local baseline file inputs remain available for direct measurements.
The independent Actions workflow requires the immutable snapshot.

Formal verification and materialization require manifest schema 4 and the current
sampling protocol (15). All acceptance thresholds remain unchanged; the new envelope makes the already required layout acceptance part of
the same automatic verification path. The snapshot must include the complete
`layout-pair/` directory, its four phases' provenance/samples/journals and its
manifest. Missing, changed, failed or independently collected incompatible
supplements cannot satisfy the contract. Legacy schema 1 mean-only campaigns and
schema 2 envelopes without bound layouts and schema 3 envelopes without kernel
memory policy cannot approve release; every historical
raw observation remains under its original source/schema for audit.

## Kernel memory policy is part of comparability

The runtime envelope binds the Linux kernel release, global THP enabled/defrag
policies, every exposed per-size anonymous/shmem mTHP policy, and the process's complete
`PR_GET_THP_DISABLE` mode (0, 1 or 3). Policy reads happen outside API timers, before
and after profiles/campaigns; they never write sysfs or change process policy.
Missing/unreadable controls, unsupported process queries, ambiguous choices and
inconsistent four-phase/after snapshots refuse acceptance. Kernels with only the
legacy global interface record an explicit empty per-size map. Newer kernels can
expose shmem-only sizes: anonymous/shmem interface absence is recorded as null,
not inferred as `never`, and a size with neither interface is rejected.

Base page size alone does not describe allocation/fault behavior. Linux mTHP may
back several base pages per fault; fault counts must not be converted directly
into bytes or treated as exclusive codec CPU time. See the
[Linux THP/mTHP controls](https://docs.kernel.org/admin-guide/mm/transhuge.html).
The envelope records policy snapshots, not physical folio ownership, continuous
configuration monitoring or physical-host exclusivity.

New standalone qualifications use `baseline-qualification-v2`; paired layouts use
`verify-layout-paired-v2` with `verify-layout-diagnostic-v3` phase envelopes. Historical v1
records keep their original source/contract, remain descriptively replayable and
cannot acquire missing policy retrospectively. Neither qualification schema is
release approval. The existing frozen protocol-15 qualification is not restarted
or rewritten; final candidate evidence must be collected under schema 4. Sampler
protocol 15, original per-call work, duration/distribution/drift and regression
thresholds are unchanged.

## Why the earlier single-batch campaign was rejected

The complete earlier cohort remains rejected: 18/252 repeat checks exceeded 5%,
including 6 baseline and 12 candidate checks, with maximum drift 21.18%. Some
failing small-file batches lasted only 0.14–0.98 ms and stream batches 0.90–3.64 ms.
They had one mean per case and no independent warmup or sample distribution.
However, 260–294 ms batches also drifted; short intervals cannot explain every
failure. Whole-campaign CPU snapshots cannot determine the per-case effects of
migration, scheduler delay or clock frequency. The new protocol addresses the
confirmed measurement gaps and adds diagnostics; its implementation alone is not
accepted performance evidence or permission to publish.


## Private diagnosis on the existing VM

When the same baseline remains variable, collect a separate complete 9.0.0-only
resource diagnosis under the same reserved CPU partition:

```bash
cargo run --locked --manifest-path candidate/xtask/Cargo.toml --package xtask -- diagnose-release-vm \
  --baseline /test/fresh-baseline --output /test/new-private-diagnosis \
  --isolation-cgroup /sys/fs/cgroup/reserved-diagnosis
```

The sampler is shared, but diagnostic mode adds observations of every live
process thread and minor/major page faults, with anonymous stable thread slots.
It stores no raw process/thread IDs or start times. Snapshots occur outside the
operation timers and their cost is reported. They span the full invocation,
including input preparation and observation effects, so they cannot be treated
as hardware counters for the inner codec interval. New/departed threads are
reported rather than silently included in cumulative differences.

The complete 126-case catalog is calibrated, warmed and sampled nine times on
published 9.0.0. A new output directory is created with mode 0700; retain these
observations privately. The manifest identifies baseline and diagnostic-tool
sources and uses `baseline-vm-diagnostic-v1`, not a release-evidence schema.
Short diagnostic samples are retained and flagged, not discarded. Formal release
checks still reject insufficient intervals. Successful collection means data is
available, not that performance passed.
The extra process observation is deliberately rejected by the formal release
telemetry validator. It cannot substitute for complete A1/B1/B2/A2 acceptance.

Linux counters are interpreted using the
[/proc stat definitions](https://docs.kernel.org/filesystems/proc.html) and
[schedstat definitions](https://docs.kernel.org/scheduler/sched-stats.html).
Hardware cycles/cache misses and frequency were unavailable in the observed VM;
no particular frequency or physical-host cause is inferred from that absence.

Allocator state is a diagnostic variable: a separate syscall trace can identify
page reclamation (`MADV_DONTNEED`) and repeated minor faults. Preserve the trace
privately and state whether its interval includes fixture/observer work. Tracing
and allocator-policy probes are separate experiments; neither is release
acceptance. A probe that changes both mmap and trim controls identifies the
combined policy effect, not either control in isolation. The
[GNU libc tunables documentation](https://sourceware.org/glibc/manual/latest/html_node/Memory-Allocation-Tunables.html)
describes the dynamic allocation thresholds. Do not remove allocation costs,
relax gates, or selectively rerun cases to hide an unstable baseline.

## Published rejected audit snapshot

The [complete protocol-2 rejected campaign](https://github.com/houseme/rustfs-erasure-codec/tree/f12cbb675e9379d58bfc7217c41f6415778e1c83)
retains every calibration/warmup/sample JSON and file binding without changing
numeric observations. It is audit data, not an accepted baseline. The
[online real-data negative preflight](https://github.com/houseme/rustfs-erasure-codec/actions/runs/39114330164)
rejected unstable distributions on main `8f775a2`, and skipped release-preflight
and publication. The input's complete validator file set was reviewed for
credentials, internal addresses and private paths; ancillary SSH/launcher logs
remain private. Do not configure this rejected commit as accepted evidence.
Protocol 4 requires new complete calibration and capture on both releases;
previous timing distributions cannot establish its acceptance.

A complete protocol-3 baseline diagnostic was also rejected: 101 short samples,
21 unstable distributions across two phases, and 12/126 repeat drifts above 5%.
Its raw traces exposed the missing warmup rehearsal in calibration. Protocol 4
repairs that contract; its implementation and unit tests are not performance
acceptance, and the earlier rejected observations are not discarded.

## ARM64 contexts and local Docker isolation

When Linux ARM64 omits cpuinfo `model name`, the context binds every reserved
CPU's reported implementer/architecture/variant/part/revision and ISA flags in a
canonical guest identity. Named-model contexts keep their prior string. Missing,
duplicate or malformed CPU records are refused; an unknown architecture receives
no invented identity. These guest fields establish neither physical-host identity
nor exclusivity. Worker preparation, protocol 15 and source binding are unchanged.

A Docker cpuset or taskset mask alone does not satisfy `isolation_context`.
Capture must occupy a valid exclusive child partition with matching affinity,
no nested workloads and no foreign processes. The local OrbStack ARM64 probe
refused ancestor delegation and produced an invalid partition; the guard was not
weakened. Its [execution status](docker-arm64-preflight-2026-10-20.md) is not
qualification, ABBA or accepted release evidence. Use an environment that can
meet the existing isolation contract before formal capture.

## Same-version qualification before candidate capture

Use the existing controller to qualify published 9.0.0 once after a concrete
execution-contract or environment correction. Run inside the authorized exclusive
VM CPU partition with a clean frozen tool checkout and a clean baseline checkout:

```sh
cargo xtask release-evidence qualify-baseline \
  --baseline /path/to/published-9.0.0 --output /path/to/new-qualification \
  --isolation-cgroup /sys/fs/cgroup/owned-reservation
```

This shares the formal renderer, source-specific Cargo build, complete calibration,
raw journal preservation and overlay ownership with candidate capture. It requires
all 126 cases, matching caller/preparation/random-input contracts, actual fixed TID
placement, the existing minimum durations and 10% distribution width. It stops
after a complete unstable phase. A1/A2 drift must be at most 5%, including the exact
boundary. It keeps every row and case check; there is no automatic retry or stable
subset. Thread runtime and runnable-wait summaries are exported separately from
wall and inner measured time; they do not identify CPU frequency or host effects.

Success is written only after safe overlay cleanup. `qualification.json` is a
same-version prerequisite, always `release_approval=false` and
`candidate_attribution=null`. It is not a release manifest, cannot be materialized
as evidence, and does not waive dynamic-buffer geometry, paired-layout or full
candidate ABBA acceptance. A failure preserves its logs and completed sample files;
the CLI also writes `report.json` with the original refusal.

The existing `analyze_baseline_variability.py --capture ... --output ...` replays
both historical baseline controls and this qualification schema. Use the matching
sampler protocol/renderer; it preserves every warmup/sample and source/member
digest, distinguishes a missing A2 from a completed repeat, and never changes the
qualification or release decision. A descriptive replay cannot prove physical-host
exclusivity or internal/dynamic-buffer equivalence.

Protocol 14 adds bounded-stack `/proc/self/stat` process minor/major fault counters
at every observation endpoint, including worker faults and excluding child
processes. This reuses the ordinary observer and allocates no Rust heap storage;
the opt-in allocating thread diagnostic is not substituted for formal telemetry.
Counters bracket the wall timer and are not exact inner-operation event counts.
They expose page-fault transitions without claiming a unique physical cause. All
calibration and phase rows require nonnegative monotonic counters. Historical
protocol-13 failures stay bound to their frozen renderer; no performance success
is transferred to protocol 14, and no warmup, sample or threshold is relaxed.

## Adjacent same-version diagnostic

When retained same-version workers are separated by a long phase interval, test
that specific temporal condition with the complete case catalog before changing
runtime algorithms. This controller is **diagnostic only** and cannot be supplied
as a qualification or final release manifest:

```sh
cargo xtask diagnose-adjacent-baseline capture \
  --prior /test/original-qualification \
  --baseline /test/original-published-9.0.0 \
  --output /test/new-private-adjacent \
  --isolation-cgroup /sys/fs/cgroup/owned-reservation
cargo xtask diagnose-adjacent-baseline replay \
  --prior /test/original-qualification --output /test/new-private-adjacent
```

Use a committed, frozen tool checkout containing the exact published baseline and
prior tool commits. The prior directory must preserve provenance, partial control
metadata and all original calibration members. Its completed calibration supplies
only frozen workload budgets: there is no adaptive count selection or inherited
performance success. Use the original baseline checkout to avoid introducing a
new executable path; refuse changed caller geometry or legacy runtime context.
A previously recorded kernel policy must also match; only absent
historical policy stays explicitly unknown.

The plan declares all 126 cases, each as fresh-process A1 immediately followed by
fresh-process A2, with the original three warmups and nine samples. It preserves
every original API action and protocol-15 duration floor. The controller records
monotonic worker intervals, complete kernel policy before/after each worker and
member hashes; a pair start gap above 10 s is refused. A raw contract, duration,
source or context failure stops and preserves the original journal. Statistical
failures remain in the complete cohort without retries. Replay checks all 252
ordered workers and 3,024 observations against raw logs and the original input
and caller/preparation contracts, using the exact frozen diagnostic tool source.

The output always states `release_approval=false`, `candidate_attribution=null`
and `formal_qualification=false`. It does not replace the existing phase-major
same-version prerequisite, final candidate/layout ABBA or strict preflight. Keep
raw files private unless their specific publication is authorized; this mode adds
no artifact upload or publishing action.

### Analyze complete adjacent service windows

A small parent-recorded worker start gap is not an inner API timestamp. Once the
whole private campaign and resource cleanup have completed, extend the same
baseline variability analysis with the frozen controller's original strict replay:

```sh
cargo xtask analyze-baseline-variability \
  --adjacent-capture /test/completed-private-campaign \
  --prior /test/original-qualification \
  --frozen-tool /test/trusted-frozen-tool \
  --output /test/new-private-adjacent-analysis.json
```

The campaign root must contain `adjacent/` and `reservation/`; the frozen tool is
an explicit trusted checkout, with the original commit object available and the
same complete tree/lock/controller bytes. Pure rebase with an identical complete
tree is supported. The analyzer never fetches a tool or runs a path from captured
data. It creates a private checkout of that trusted Rust source, verifies its
complete tree/lock identity, and builds `xtask` with a locked offline release
build in that checkout's own target directory. Dependencies must already be
available locally. Frozen models run through a bounded native-helper process on
a Unix verification host; no Python interpreter is invoked. Recorded historical
controller files remain identity inputs and are not executed. The analyzer
replays every retained worker and computes descriptive summaries without new
codec measurements.
Current policy validation also refuses a malformed v2 prior or a changed known
policy, even when the older frozen controller predates that refusal.

All 252 workers, 3,024 observations, prior calibration members and original logs
must validate. Resource restoration and absence of failure markers are mandatory.
A bounded original byte snapshot is retained; streaming rechecks refuse member or
tool changes across validation without duplicating the whole snapshot in memory.
Service/endpoint/distribution summaries share the phase-major analyzer's code and
keep all warmups, samples and statistical failures.

For each worker, `outside_wall = worker_elapsed - sum(original wall_ns)`. A
conservative upper bound from the end of the last A1 wall/workload window to the
start of the first A2 wall/workload window is:

```text
outside_wall(A1) + parent_interworker_gap + outside_wall(A2)
```

The first A2 window is a warmup. To bound the gap to its first **measured sample**,
add all three A2 warmup wall intervals. The report also retains the full pair
envelope from A1 parent start to A2 parent end, containing all windows in both
workers. It never treats a metric-median rank as a timestamp.

The gap bound includes all setup, teardown and inter-observation overhead in both workers,
so it may overestimate the actual workload-window gap. It uses integer wall
intervals; the aggregate floating-point `timed_ns` is not treated as an absolute
inner API boundary. Every original case receives its own bound. There is no
retrospective gate on these observed bounds, no inferred inner API timestamp and
no claim that temporal separation uniquely caused historical drift. Missing old
kernel policy, remaining dynamic/internal geometry and physical-host effects stay
explicit limitations. All approval/qualification flags remain false.


## Whole-worker execution-rate diagnostic

Extend the existing baseline-only VM diagnosis after a complete restored-resource
adjacent control. Explicitly trust the frozen tool used for that control; the
analyzer validates all 126 cases before deriving every failed case and the
original counts. `baseline-worker-frequency-v1` fixes four fresh workers per
failed case and the original three warmups/nine samples. No arbitrary case,
count or repetition override is accepted. A private external resource guard must
reserve the original CPU set and verify restoration after capture.

```sh
cargo xtask diagnose-release-vm \
  --frequency-from-adjacent /private/complete-adjacent-campaign \
  --prior /private/original-qualification \
  --frozen-tool /private/trusted-original-tool \
  --baseline /private/original-baseline \
  --isolation-cgroup /sys/fs/cgroup/owned-partition \
  --output /private/new-frequency-capture

cargo xtask diagnose-release-vm --replay-frequency \
  --frequency-from-adjacent /private/complete-adjacent-campaign \
  --prior /private/original-qualification \
  --frozen-tool /private/trusted-original-tool \
  --output /private/new-frequency-capture
```

Requires existing readable `/dev/cpu/<cpu>/msr` for all recorded CPUs. The
controller only uses `O_RDONLY`/`pread`; it does not load modules, write registers
or change CPU policy. Unavailable counters stop capture, preserving its failure.
Capture/replay bind full input member hashes, original journals, frozen source,
context and counter endpoints. Replay is offline and never needs MSR access.
A completed capture is still diagnostic, regardless of its observed timings.

APERF/MPERF/TSC deltas cover whole worker invocations, including Cargo/setup,
warmups, samples, export, kernel and other guest activity. Retain per-CPU raw
reads, non-atomic TSC skew and conservative TSC delta bounds. Idle CPUs keep
zero deltas and an unknown APERF/MPERF ratio; invalid/reset/wrapped counters or
zero aggregate activity are refused. The measuring CPU must have activity.
Virtualized-counter fidelity and physical-host interference remain unproven.
Do not infer GHz, exclusive API cycles or per-sample frequency, normalize timings,
approve candidate attribution or treat this failed-case cohort as full release
qualification. Raw snapshots remain private unless separately authorized.
