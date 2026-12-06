# Compact GF16 final FFT plans

In `std` builds, the GF16 forward FFT plan stores its final radix-2 stage
as a pair count. Each coefficient is read from an even index in the shared
skew table. A partial last pair rounds up to include its padding lane.
When forward FFT pruning selects one output, the final stage visits its pair
directly.

## Cold allocation requests

The native ARM64 probe initialized the field tables before measuring the
first operation for each layout. It prepared the shard buffers outside the
measurement and checked the complete encoded parity or requested recovery
bytes afterward. Requested bytes sum the sizes passed to allocations and
reallocations.

| Operation | Baseline requests | Candidate requests | Baseline bytes | Candidate bytes |
| --- | ---: | ---: | ---: | ---: |
| 16+8 encoding, 64 B | 6 | 5 | 1,824 | 1,696 |
| 16,382+4 selective recovery, 64 B | 58 | 45 | 3,885,402 | 3,099,034 |

## Paired timing

Both revisions ran in the same process with one macOS ARM64 worker,
Rust 1.100.1 release builds, and `simd-accel`. The baseline source was
`dca0f1fc` with a temporary package version change to let Cargo link it
beside the candidate. Each revision reused its own shard buffers across rounds.
Each workload alternated ABBA and BAAB rounds. Elapsed time and Darwin
thread CPU time are means in microseconds per call. Rows with more than
5% same-side drift were excluded. Both wide rows use the same repeat.

The early `no_std` candidate increased wide recovery time by 5.42% and
5.90% in two drift-qualified runs. This change applies to `std` builds.

| Metric | Workload | A1 µs | B1 µs | B2 µs | A2 µs | Change |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| CPU | 16+8 encoding, 64 B | 1.048 | 1.045 | 1.049 | 1.052 | −0.33% |
| Elapsed | 16+8 encoding, 64 B | 1.049 | 1.046 | 1.050 | 1.054 | −0.35% |
| CPU | 16+7 encoding, 64 KiB + 64 B | 162.592 | 163.209 | 162.552 | 163.113 | +0.02% |
| Elapsed | 16+7 encoding, 64 KiB + 64 B | 163.159 | 163.739 | 163.299 | 163.793 | +0.03% |
| CPU | 16+8 encoding, 1 MiB | 2751.601 | 2747.639 | 2753.938 | 2756.161 | −0.11% |
| Elapsed | 16+8 encoding, 1 MiB | 2773.224 | 2766.796 | 2772.701 | 2778.164 | −0.21% |
| CPU | 16+8 recovery, 64 B | 3.892 | 3.864 | 3.827 | 3.854 | −0.70% |
| Elapsed | 16+8 recovery, 64 B | 3.923 | 3.898 | 3.857 | 3.888 | −0.71% |
| CPU | 15+7 recovery, 64 KiB + 64 B | 517.307 | 516.459 | 519.102 | 522.515 | −0.41% |
| Elapsed | 15+7 recovery, 64 KiB + 64 B | 518.726 | 518.446 | 523.652 | 524.298 | −0.09% |
| CPU | 16+8 recovery, 1 MiB | 9122.972 | 9225.765 | 9113.597 | 9078.463 | +0.76% |
| Elapsed | 16+8 recovery, 1 MiB | 9654.854 | 9836.944 | 9640.696 | 9477.998 | +1.80% |
| CPU | 16,382+4 recovery, 64 B | 4676.596 | 4664.505 | 4629.115 | 4670.023 | −0.57% |
| Elapsed | 16,382+4 recovery, 64 B | 4680.364 | 4669.223 | 4633.207 | 4675.843 | −0.57% |
