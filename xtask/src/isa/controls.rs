//! Replay independently calibrated verification phases and address controls.
use super::{MIN_NS, STAGES};
use crate::{Args, Result, artifact, statistics};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Timing {
    iterations: u64,
    warmup_ns: [u64; 3],
    samples_ns: [u64; 9],
}
type Cases = BTreeMap<String, Vec<Timing>>;

fn read(root: &Path, arch: &str, round: u8) -> Result<Cases> {
    let (automatic, backends): (_, &[_]) = match arch {
        "aarch64" => ("rust-neon", &["rust-neon"]),
        "x86_64" => ("rust-gfni-avx512", &["rust-avx2", "rust-gfni-avx512"]),
        _ => return Err("unsupported architecture".into()),
    };
    let load = |file: String, kind: &str, backend: &str, cpus: u64| -> Result<Vec<Value>> {
        let mut v: Value = artifact::read_json(&root.join(&file))?;
        if v["schema"] != "gf8-verify-control-v1"
            || v["arch"] != arch
            || v["kind"] != kind
            || v["backend"] != backend
            || v["cpus"] != cpus
            || v["release_approval"] != false
            || v["cases"].as_array().map(Vec::len) != Some(8)
        {
            return Err(format!("wrong identity or case count in {file}").into());
        }
        Ok(serde_json::from_value(v["cases"].take())?)
    };
    let mut cases = Cases::new();
    for stage in STAGES {
        let rows = load(format!("verify-{round}-{stage}.json"), stage, automatic, 2)?;
        for (i, mut row) in rows.into_iter().enumerate() {
            let shape = if i < 4 { "4x2-65536" } else { "10x4-1048589" };
            let condition = ["valid", "head", "middle", "tail"][i % 4];
            let id = format!("{shape}-{condition}");
            if row["case"] != id {
                return Err(format!("expected {id} in {stage}").into());
            }
            cases
                .entry(id)
                .or_default()
                .push(serde_json::from_value(row["timing"].take())?);
        }
    }
    for backend in backends {
        let rows = load(format!("{backend}-{round}.json"), "layout", backend, 1)?;
        let len = if arch == "aarch64" { 4194304 } else { 1048576 };
        for (i, mut row) in rows.into_iter().enumerate() {
            let (placement, offsets) = [
                ("shared", [0, 0, 0]),
                ("unaligned", [1, 63, 63]),
                ("forward", [0, 0, 64]),
                ("reverse", [0, 64, 0]),
            ][i / 2];
            let op = if i % 2 == 0 {
                "mul_slice"
            } else {
                "mul_slice_xor"
            };
            let id = format!("{op}-{len}-{placement}");
            if row["case"] != id
                || row["offsets"] != json!(offsets)
                || row["phases"].as_array().map(Vec::len) != Some(4)
            {
                return Err(format!("invalid layout control {id}").into());
            }
            let mut times = Vec::new();
            for (j, stage) in STAGES.iter().enumerate() {
                let phase = &mut row["phases"][j];
                if phase["stage"] != *stage {
                    return Err(format!("invalid phase in {id}").into());
                }
                times.push(serde_json::from_value(phase["timing"].take())?);
            }
            cases.insert(format!("{backend}/{id}"), times);
        }
    }
    Ok(cases)
}

fn compare(id: &str, rounds: [&[Timing]; 2]) -> Result<Value> {
    if rounds[0] == rounds[1] {
        return Err(format!("duplicate observations for {id}").into());
    }
    let mut ns = [[0.; 4]; 2];
    let mut max_width = 0.0_f64;
    let mut shortest = u64::MAX;
    let mut max_drift = 0.0_f64;
    let mut changes = [0.; 2];
    let mut worst = f64::NEG_INFINITY;
    let drift = |a: f64, b: f64| (b - a).abs() / a;
    for (i, round) in rounds.iter().enumerate() {
        if round.len() != 4 {
            return Err("incomplete ABBA".into());
        }
        for (j, t) in round.iter().enumerate() {
            if t.iterations == 0 || t.warmup_ns.contains(&0) || t.samples_ns.contains(&0) {
                return Err(format!("invalid counts in {id}").into());
            }
            let samples = t.samples_ns.map(Value::from);
            let (median, width) = statistics::center(samples.iter())?;
            shortest = shortest.min(*t.samples_ns.iter().min().unwrap());
            max_width = max_width.max(width);
            ns[i][j] = statistics::positive(&median)? / t.iterations as f64;
        }
        let [a1, b1, b2, a2] = ns[i];
        max_drift = max_drift.max(drift(a1, a2)).max(drift(b1, b2));
        changes[i] = (b1 + b2) / (a1 + a2) - 1.;
        let fastest = a1.min(a2);
        worst = worst.max((b1.max(b2) - fastest) / fastest);
    }
    let cross = ns[0]
        .iter()
        .zip(ns[1])
        .map(|(&a, b)| drift(a, b))
        .fold(0., f64::max);
    let stable = shortest >= MIN_NS && max_width <= 0.10 && max_drift <= 0.05 && cross <= 0.05;
    let limit = if id.contains('/') {
        0.10
    } else {
        crate::benchmark_contract::CONTRACT.default_thresholds["verify"]
    };
    Ok(
        json!({"case":id,"ns_per_call":ns,"shortest_ns":shortest,"max_width":max_width,
        "max_drift":max_drift,"cross_run_drift":cross,"stable":stable,"delta":stable.then_some(changes),
        "limit":limit,"worst_delta":stable.then_some(worst),"passed":stable && worst<=limit}),
    )
}

pub(crate) fn run(args: &Args) -> Result<bool> {
    let dir = Path::new(args.required("--input")?);
    let arch = args.required("--arch")?;
    let first = read(dir, arch, 1)?;
    let second = read(dir, arch, 2)?;
    let cases: Vec<Value> = first
        .iter()
        .map(|(id, t)| compare(id, [t, &second[id]]))
        .collect::<Result<_>>()?;
    let pass = cases.iter().all(|c| c["passed"] == true);
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({"schema":"verify-control-report-v1",
        "arch":arch,"phases":STAGES,"release_approval":false,"passed":pass,"cases":cases}))?
    );
    Ok(pass)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn times(scale: u64) -> Vec<Timing> {
        (0..4)
            .map(|_| Timing {
                iterations: 1000 * scale,
                warmup_ns: [MIN_NS; 3],
                samples_ns: [MIN_NS * scale; 9],
            })
            .collect()
    }
    #[test]
    fn normalize_independent_counts_and_refuse_reuse() {
        let a = times(1);
        let mut b = times(2);
        assert!(compare("verify", [&a, &a]).is_err());
        assert_eq!(compare("verify", [&a, &b]).unwrap()["passed"], true);
        b[0].samples_ns.fill(210_000_001);
        assert!(compare("verify", [&a, &b]).unwrap()["delta"].is_null());
        b[1].iterations = 0;
        assert!(compare("verify", [&a, &b]).is_err());
    }
    #[test]
    fn within_round_drift_width_and_latency_are_independent() {
        let mut a = times(1);
        let mut b = times(2);
        for t in [1, 2] {
            a[t].samples_ns.fill(111_000_000);
            b[t].samples_ns.fill(222_000_000);
        }
        assert_eq!(compare("verify", [&a, &b]).unwrap()["passed"], true);
        assert_eq!(compare("avx2/xor", [&a, &b]).unwrap()["passed"], false);
        b[0].samples_ns[7..].fill(220_000_001);
        assert!(compare("verify", [&a, &b]).unwrap()["delta"].is_null());
        b[0].samples_ns.fill(200_000_000);
        a[3].samples_ns.fill(106_000_000);
        b[3].samples_ns.fill(212_000_000);
        assert!(compare("verify", [&a, &b]).unwrap()["delta"].is_null());
    }
}
