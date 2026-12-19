#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 2 ]]; then
  echo "usage: $0 <baseline-ref> <candidate-ref>" >&2
  exit 2
fi

cd "$(dirname "${BASH_SOURCE[0]}")/.."
BASELINE=$(git rev-parse --verify --end-of-options "$1^{commit}")
CANDIDATE=$(git rev-parse --verify --end-of-options "$2^{commit}")
if ! git diff --quiet "$BASELINE" "$CANDIDATE" -- benches/galois_backend.rs benches/common/mod.rs tests/common/mod.rs; then
  echo "kernel harness or fixtures differ between commits" >&2
  exit 2
fi
BACKEND="${RSE_ABBA_BACKEND:-auto}"
FEATURES="${RSE_ABBA_FEATURES:-std simd-accel}"
SAMPLE_SIZE="${RSE_ABBA_SAMPLE_SIZE:-20}"
WARMUP_TIME="${RSE_ABBA_WARMUP_TIME:-2}"
MEASUREMENT_TIME="${RSE_ABBA_MEASUREMENT_TIME:-2}"
COOLDOWN_SECONDS="${RSE_ABBA_COOLDOWN_SECONDS:-20}"
DRIFT_THRESHOLD="${RSE_ABBA_DRIFT_THRESHOLD:-0.05}"
CPUSET="${RSE_ABBA_CPUSET:-}"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
OUT_DIR="${RSE_ABBA_OUT_DIR:-target/benchmark-smoke/galois-backend-abba-${STAMP}-${BACKEND}-${BASELINE:0:8}-${CANDIDATE:0:8}}"
mkdir -p "$(dirname "$OUT_DIR")"
mkdir "$OUT_DIR" # never append a new campaign to a prior one
OUT_DIR=$(cd "$OUT_DIR" && pwd)
TOOLS="$OUT_DIR/rse-tools"
HOST="$(rustc -vV | sed -n 's/^host: //p')"
BUILD=$(mktemp -d "${TMPDIR:-/tmp}/rse-abba.XXXXXXXX")
trap 'rm -rf -- "$BUILD"' EXIT

# Resolve refs once. Neither Cargo nor git is invoked during the four phases.
cargo build --locked --release --package xtask --target "$HOST" --target-dir target/rse-tools
cp "target/rse-tools/$HOST/release/xtask" "$TOOLS"
prepare() {
  local side=$1 commit=$2 executable
  mkdir "$BUILD/$side"
  git archive "$commit" | tar -x -C "$BUILD/$side"
  (
    cd "$BUILD/$side"
    cargo bench --locked --no-run --bench galois_backend --features "$FEATURES" \
      --target "$HOST" --target-dir "$BUILD/$side/target" --message-format=json
  ) >"$BUILD/$side.json"
  executable=$(jq -ers '[.[] | select(.reason=="compiler-artifact" and .target.name=="galois_backend" and .executable!=null) | .executable] | if length==1 then .[0] else error("expected one kernel executable") end' "$BUILD/$side.json")
  cp "$executable" "$OUT_DIR/$side"
}
prepare A "$BASELINE"
if [[ "$BASELINE" == "$CANDIDATE" ]]; then
  cp "$OUT_DIR/A" "$OUT_DIR/B"
else
  prepare B "$CANDIDATE"
fi
(
  cd "$OUT_DIR"
  if command -v sha256sum >/dev/null; then
    sha256sum A B rse-tools
  else
    shasum -a 256 A B rse-tools
  fi
) >"$OUT_DIR/SHA256SUMS"
"$TOOLS" abba-metadata --output "$OUT_DIR/run-meta.json" \
  --baseline-ref "$BASELINE" --candidate-ref "$CANDIDATE" \
  --backend-override "$BACKEND" --features "$FEATURES" \
  --sample-size "$SAMPLE_SIZE" --warmup-time "$WARMUP_TIME" \
  --measurement-time "$MEASUREMENT_TIME" --cooldown-seconds "$COOLDOWN_SECONDS" \
  --drift-threshold "$DRIFT_THRESHOLD" --cpuset "$CPUSET"

for stage in A1 B1 B2 A2; do
  side=${stage:0:1}
  commit=$BASELINE
  if [[ "$side" == B ]]; then commit=$CANDIDATE; fi
  if [[ "$stage" != A1 && "$COOLDOWN_SECONDS" != 0 ]]; then
    sleep "$COOLDOWN_SECONDS"
  fi
  echo "==> $stage $commit backend=$BACKEND"
  command=("$OUT_DIR/$side" --bench --noplot --sample-size "$SAMPLE_SIZE"
    --warm-up-time "$WARMUP_TIME" --measurement-time "$MEASUREMENT_TIME")
  if [[ -n "$CPUSET" ]]; then command=(taskset -c "$CPUSET" "${command[@]}"); fi
  CRITERION_HOME="$OUT_DIR/$stage" RSE_BACKEND_OVERRIDE="$BACKEND" RSE_STRICT_BACKEND_OVERRIDE=1 \
    "${command[@]}" 2>&1 | tee "$OUT_DIR/$stage.log"
  extract=("$TOOLS" extract-criterion --stage "$stage" --commit "$commit"
    --backend-override "$BACKEND" --require-kernel-matrix --criterion-root "$OUT_DIR/$stage"
    --csv "$OUT_DIR/estimates.csv" --jsonl "$OUT_DIR/estimates.jsonl" --updated-after-epoch 0)
  if [[ "$stage" == A1 ]]; then extract+=(--write-header); fi
  "${extract[@]}"
done

"$TOOLS" analyze-abba --csv "$OUT_DIR/estimates.csv" \
  --summary-json "$OUT_DIR/summary.json" --summary-md "$OUT_DIR/summary.md" \
  --drift-threshold "$DRIFT_THRESHOLD"
echo "saved: $OUT_DIR"
