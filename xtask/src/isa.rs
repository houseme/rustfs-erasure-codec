//! Offline screening of pinned GF8 workers. Never eligible for release approval.
mod contract;
pub(crate) mod controls;

use crate::{Args, Result, artifact, benchmark_contract::CONTRACT, statistics};
use contract::{CASES, Campaign, Capture, SCHEMA, STAGES, active, backends};
use serde_json::{Value, json};
use std::path::Path;

const MIN_NS: u64 = 100_000_000;

fn analyze_campaign(campaign: &Campaign, expected: &str) -> Result<Value> {
    if campaign.baseline_backend != expected
        || campaign.candidate_backend != expected
        || campaign.rows.len() != CASES.len()
    {
        return Err(format!(
            "{}: backend mismatch or incomplete cases",
            campaign.requested
        )
        .into());
    }
    let mut rows = Vec::new();
    let mut quality = true;
    let mut regression = false;
    for (row, (op, len)) in campaign.rows.iter().zip(CASES) {
        if row.operation != op || row.length != len || row.iterations == 0 {
            return Err(format!("invalid or misordered {op}/{len} case").into());
        }
        let mut medians = [0_u64; 4];
        let mut widths = [0.; 4];
        let mut shortest = u64::MAX;
        for (index, phase) in row.phases.iter().enumerate() {
            if phase.stage != STAGES[index]
                || phase.warmup_ns.contains(&0)
                || phase.samples_ns.contains(&0)
            {
                return Err(format!("invalid phase or duration for {op}/{len}").into());
            }
            shortest = shortest.min(*phase.samples_ns.iter().min().unwrap());
            let samples = phase.samples_ns.map(Value::from);
            let (median, width) = statistics::center(samples.iter())?;
            medians[index] = statistics::uint(&median)?;
            widths[index] = width;
        }
        let [a1, b1, b2, a2] = medians;
        let drift = |later: u64, earlier: u64| later.abs_diff(earlier) as f64 / earlier as f64;
        let repeats = [drift(a2, a1), drift(b2, b1)];
        let stable = shortest >= MIN_NS
            && widths.iter().all(|w| *w <= 0.10)
            && repeats.iter().all(|d| *d <= 0.05);
        quality &= stable;
        let threshold = match op {
            "mul_slice" | "mul_slice_xor" => 0.10,
            _ => CONTRACT.default_thresholds[op],
        };
        // Worst of all four latency comparisons, without averaging away a slow repeat.
        let baseline = a1.min(a2);
        let worst = (b1.max(b2) as i128 - baseline as i128) as f64 / baseline as f64;
        regression |= worst > threshold;
        let ns = medians.map(|v| v as f64 / row.iterations as f64);
        let bytes = if op.starts_with("mul_slice") {
            len
        } else {
            4 * len
        };
        rows.push(
            json!({"operation":op,"length":len,"iterations":row.iterations,
             "median_ns_per_call":ns,"candidate_mib_s":bytes as f64*1e9/1048576./((ns[1]+ns[2])/2.),
             "min_sample_ns":shortest,"widths":widths,"repeat_drift":repeats,"stable":stable,
             "latency_limit":threshold,"worst_latency_delta":worst,"regression":worst>threshold}),
        );
    }
    if !quality {
        for row in &mut rows {
            row["worst_latency_delta"] = Value::Null;
            row["regression"] = Value::Null;
        }
    }
    Ok(
        json!({"requested":campaign.requested,"active":expected,"quality_passed":quality,
        "screen_passed":quality && !regression,"rows":rows}),
    )
}

fn replay(input: Capture, arch: &str, revision: &str) -> Result<Value> {
    if input.schema != SCHEMA
        || input.arch != arch
        || input.revision != revision
        || revision.len() != 40
        || !revision.bytes().all(|b| b.is_ascii_hexdigit())
        || revision.bytes().all(|b| b == b'0')
    {
        return Err("incorrect schema, architecture or source revision".into());
    }
    let flags: &[&str] = match arch {
        "x86_64" => &["ssse3", "avx2", "avx512f", "avx512bw", "gfni"],
        "aarch64" => &["neon", "sve", "sve2"],
        _ => return Err("unsupported architecture".into()),
    };
    let names = backends(arch, &input.features);
    if !flags
        .iter()
        .copied()
        .filter(|f| input.features.iter().any(|v| v == f))
        .eq(input.features.iter().map(String::as_str))
        || names.len() < 3
        || !names
            .iter()
            .copied()
            .eq(input.campaigns.iter().map(|c| c.requested.as_str()))
    {
        return Err("invalid features or missing, duplicate or unexpected backend".into());
    }
    let mut campaigns = Vec::new();
    for campaign in &input.campaigns {
        campaigns.push(analyze_campaign(
            campaign,
            active(&campaign.requested, &names),
        )?);
    }
    let passed = campaigns.iter().all(|v| v["screen_passed"] == true);
    Ok(
        json!({"schema":SCHEMA,"revision":revision,"arch":arch,"features":input.features,"cpu":input.cpu,
        "phase_order":STAGES,"release_approval":false,"screen_passed":passed,"campaigns":campaigns}),
    )
}

fn read_capture(input: &Path, args: &Args) -> Result<Value> {
    let bytes = std::fs::read(input)?;
    let artifact::StrictJson(value) = serde_json::from_slice(&bytes)?;
    let mut report = replay(
        serde_json::from_value(value)?,
        args.required("--arch")?,
        args.required("--revision")?,
    )?;
    report["input_sha256"] = json!(artifact::hashing::digest(&bytes));
    Ok(report)
}

// Both reports were independently validated against the same ordered catalog.
fn pair(first: Value, second: Value) -> Result<Value> {
    if ["cpu", "features", "arch", "revision"]
        .iter()
        .any(|k| first[k] != second[k])
    {
        return Err("ISA repeat must use the same source, CPU and features".into());
    }
    let mut campaigns = Vec::new();
    for (i, a) in first["campaigns"].as_array().unwrap().iter().enumerate() {
        let b = &second["campaigns"][i];
        let mut drift_failures = Vec::new();
        for (j, (op, len)) in CASES.iter().enumerate() {
            for (k, stage) in STAGES.iter().enumerate() {
                let original = statistics::positive(&a["rows"][j]["median_ns_per_call"][k])?;
                let repeat = statistics::positive(&b["rows"][j]["median_ns_per_call"][k])?;
                let drift = (repeat - original).abs() / original;
                if drift > 0.05 {
                    drift_failures
                        .push(json!({"operation":op,"length":len,"stage":stage,"drift":drift}));
                }
            }
        }
        if a["rows"] == b["rows"] {
            return Err("repeat reused a backend report".into());
        }
        let quality =
            a["quality_passed"] == true && b["quality_passed"] == true && drift_failures.is_empty();
        campaigns.push(json!({"requested":a["requested"],"quality_passed":quality,
            "screen_passed": quality && a["screen_passed"]==true && b["screen_passed"]==true,
            "cross_run_failures":drift_failures}));
    }
    let passed = campaigns.iter().all(|v| v["screen_passed"] == true);
    Ok(
        json!({"schema":"gf8-isa-repeat-v1","release_approval":false,
        "screen_passed":passed,"campaigns":campaigns,"runs":[first,second]}),
    )
}

pub(crate) fn run(args: &Args) -> Result<bool> {
    let output = Path::new(args.required("--report")?);
    let first = read_capture(Path::new(args.required("--input")?), args)?;
    let report = match args.0.get("--repeat") {
        Some(path) => pair(first, read_capture(Path::new(path), args)?)?,
        None => first,
    };
    use std::io::Write;
    let mut bytes = serde_json::to_vec_pretty(&report)?;
    bytes.push(b'\n');
    std::fs::File::create_new(output)?.write_all(&bytes)?;
    for c in report["campaigns"].as_array().unwrap() {
        println!(
            "{}: quality={} screen={}",
            c["requested"], c["quality_passed"], c["screen_passed"]
        );
    }
    Ok(report["screen_passed"] == true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use contract::{Phase, Row};

    const REV: &str = "abcdef0123456789abcdef0123456789abcdef01";
    fn capture() -> Capture {
        let names = ["scalar", "rust-neon", "auto"];
        let campaigns = names
            .iter()
            .map(|name| {
                let backend = active(name, &names);
                Campaign {
                    requested: (*name).into(),
                    baseline_backend: backend.into(),
                    candidate_backend: backend.into(),
                    rows: CASES
                        .map(|(op, length)| Row {
                            operation: op.into(),
                            length,
                            iterations: 1000,
                            phases: STAGES.map(|s| Phase {
                                stage: s.into(),
                                warmup_ns: [MIN_NS; 3],
                                samples_ns: [MIN_NS; 9],
                            }),
                        })
                        .into(),
                }
            })
            .collect();
        Capture {
            schema: SCHEMA.into(),
            revision: REV.into(),
            arch: "aarch64".into(),
            features: vec!["neon".into(), "sve".into()],
            cpu: 2,
            campaigns,
        }
    }
    #[test]
    fn feature_combinations_respect_gfni_width_and_neon_only() {
        let flags = |names: &[&str]| names.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        assert_eq!(
            backends("x86_64", &flags(&["avx2", "avx512f", "gfni"])),
            ["scalar", "rust-avx2", "rust-gfni-avx2", "auto"]
        );
        let all = backends(
            "x86_64",
            &flags(&["ssse3", "avx2", "avx512f", "avx512bw", "gfni"]),
        );
        assert_eq!(all.len(), 7);
        assert_eq!(active("auto", &all), "rust-gfni-avx512");
        let report = replay(capture(), "aarch64", REV).unwrap();
        assert_eq!(report["campaigns"][2]["active"], "rust-neon");
        assert_eq!(report["screen_passed"], true);
        assert_eq!(report["release_approval"], false);
        assert_eq!(report["campaigns"][0]["rows"][6]["candidate_mib_s"], 2500.);
    }

    #[test]
    fn refuse_incomplete_mislabelled_and_mixed_inputs() {
        assert!(replay(capture(), "x86_64", REV).is_err());
        assert!(replay(capture(), "aarch64", &"b".repeat(40)).is_err());
        for change in [
            (|c: &mut Capture| {
                c.campaigns.pop();
            }) as fn(&mut Capture),
            |c| c.campaigns[1].candidate_backend = "scalar-rust".into(),
            |c| c.campaigns[2].requested = "scalar".into(),
            |c| c.features.push("avx2".into()),
            |c| c.campaigns[1].rows.swap(0, 1),
            |c| c.campaigns[0].rows[0].iterations = 0,
            |c| c.campaigns[1].rows[0].phases.swap(0, 3),
            |c| c.campaigns[2].rows[2].phases[2].samples_ns[0] = 0,
        ] {
            let mut c = capture();
            change(&mut c);
            assert!(replay(c, "aarch64", REV).is_err());
        }
    }

    #[test]
    fn short_noisy_or_drifting_samples_withhold_entire_backend() {
        for (stage, count, ns) in [
            (0, 1, MIN_NS - 1),
            (1, 2, 110_000_001),
            (2, 9, 105_000_001),
            (3, 9, 105_000_001),
        ] {
            let mut c = capture();
            c.campaigns[1].rows[8].phases[stage].samples_ns[..count].fill(ns);
            let report = replay(c, "aarch64", REV).unwrap();
            assert_eq!(report["screen_passed"], false);
            assert_eq!(report["campaigns"][0]["quality_passed"], true);
            let campaign = &report["campaigns"][1];
            assert_eq!(campaign["quality_passed"], false);
            assert!(
                campaign["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|r| r["regression"].is_null() && r["worst_latency_delta"].is_null())
            );
        }
    }

    #[test]
    fn repeat_rejects_reuse_or_changed_cpu_and_normalizes_calibration() {
        let run = |c| replay(c, "aarch64", REV).unwrap();
        let first = run(capture());
        assert!(pair(first.clone(), first.clone()).is_err());
        for (cpu, ns, expected) in [
            (3, 200_000_000, None),
            (2, 210_000_000, Some(true)),
            (2, 210_000_001, Some(false)),
        ] {
            let mut c = capture();
            c.cpu = cpu;
            for campaign in &mut c.campaigns {
                for row in &mut campaign.rows {
                    row.iterations *= 2;
                    for phase in &mut row.phases {
                        phase.samples_ns.fill(ns);
                    }
                }
            }
            let result = pair(first.clone(), run(c));
            assert_eq!(
                result.ok().and_then(|r| r["screen_passed"].as_bool()),
                expected
            );
        }
    }

    #[test]
    fn exact_boundaries_pass_and_worst_pair_cannot_hide_in_a_mean() {
        for (row, limit) in [
            (0, 110_000_000),
            (6, 110_000_000),
            (7, 112_000_000),
            (8, 115_000_000),
        ] {
            for extra in [0, 1] {
                let mut c = capture();
                let phases = &mut c.campaigns[0].rows[row].phases;
                phases[0].samples_ns[..2].fill(110_000_000);
                phases[1].samples_ns.fill(limit);
                phases[2].samples_ns.fill(limit + extra);
                phases[3].samples_ns.fill(105_000_000);
                let report = replay(c, "aarch64", REV).unwrap();
                assert_eq!(report["campaigns"][0]["quality_passed"], true);
                assert_eq!(report["screen_passed"], extra == 0);
            }
        }
    }
}
