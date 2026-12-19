use crate::{Args, Result, abba, artifact};
use serde::Serialize;
use std::{fs, io::Write, path::Path, time::UNIX_EPOCH};

#[derive(Serialize)]
struct Record<'a> {
    stage: &'a str,
    commit: &'a str,
    backend_override: &'a str,
    criterion_group: String,
    operation: &'a str,
    length_bytes: u64,
    mean_ns: f64,
    mean_lower_ns: f64,
    mean_upper_ns: f64,
}

fn directories(path: &Path) -> Result<Vec<std::path::PathBuf>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            entries.push(entry.path());
        }
    }
    entries.sort();
    Ok(entries)
}

pub(crate) fn extract(args: &Args) -> Result<()> {
    let csv_path = Path::new(args.required("--csv")?);
    let jsonl_path = Path::new(args.required("--jsonl")?);
    if csv_path == jsonl_path {
        return Err("CSV and JSONL outputs must be different files".into());
    }
    let stage = args.required("--stage")?;
    if !abba::STAGES.contains(&stage) {
        return Err("expected A1/B1/B2/A2 stage".into());
    }
    let commit = args.required("--commit")?;
    let backend = args.required("--backend-override")?;
    let strict = args.0.contains_key("--require-kernel-matrix");
    let updated_after: f64 = args.required("--updated-after-epoch")?.parse()?;
    if !updated_after.is_finite() || updated_after < 0.0 {
        return Err("updated-after-epoch must be finite and nonnegative".into());
    }
    let mut records = Vec::new();
    for group in directories(Path::new(args.get("--criterion-root", "target/criterion")))? {
        let name = group
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or("non-UTF8 Criterion group")?;
        if abba::operation(name).is_none() {
            continue;
        }
        for length in directories(&group)? {
            let Some(length_bytes) = length
                .file_name()
                .and_then(|v| v.to_str())
                .and_then(|v| v.strip_prefix("len_"))
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|v| *v > 0)
            else {
                continue;
            };
            let path = length.join("new/estimates.json");
            if !path.is_file() {
                continue;
            }
            if path
                .metadata()?
                .modified()?
                .duration_since(UNIX_EPOCH)?
                .as_secs_f64()
                < updated_after
            {
                continue;
            }
            // Criterion truncates long directory components (notably GFNI).
            // Preserve the full group identity written by the benchmark itself.
            let metadata = path.with_file_name("benchmark.json");
            let group_id = if strict || metadata.exists() {
                #[derive(serde::Deserialize)]
                struct Identity {
                    group_id: String,
                    function_id: String,
                }
                let id: Identity = crate::artifact::read_json(&metadata)?;
                // The kernel labels are ASCII. Windows also folds directory names.
                let directory = id.group_id.get(..64).unwrap_or(&id.group_id);
                if !directory.eq_ignore_ascii_case(name)
                    || id.function_id != format!("len_{length_bytes}")
                {
                    return Err("Criterion identity conflicts with result directory".into());
                }
                id.group_id
            } else {
                name.to_owned()
            };
            let (operation, _) = abba::operation(&group_id).ok_or("invalid kernel group")?;
            let [mean, lower, upper] = crate::artifact::criterion_mean(&path)?;
            records.push(Record {
                stage,
                commit,
                backend_override: backend,
                criterion_group: group_id,
                operation,
                length_bytes,
                mean_ns: mean,
                mean_lower_ns: lower,
                mean_upper_ns: upper,
            });
        }
    }
    if records.is_empty() {
        return Err("no galois_backend Criterion estimates found".into());
    }
    if strict {
        let label = abba::operation(&records[0].criterion_group)
            .ok_or("missing kernel label")?
            .1;
        let (selected, requested) = label
            .split_once("_override_")
            .ok_or("missing kernel override")?;
        let expected = if backend == "scalar" {
            "scalar-rust"
        } else {
            backend
        };
        if selected.is_empty()
            || requested != backend
            || (backend != "auto" && selected.split('_').next() != Some(expected))
        {
            return Err("kernel dispatch conflicts with backend override".into());
        }
        let mut cells = std::collections::BTreeSet::new();
        for record in &records {
            if abba::operation(&record.criterion_group) != Some((record.operation, label))
                || ![65536, 1048576, 4194304].contains(&record.length_bytes)
                || !cells.insert((record.operation, record.length_bytes))
            {
                return Err("mixed, unexpected or duplicate kernel estimates".into());
            }
        }
        if cells.len() != 6 {
            return Err(
                "incomplete kernel matrix: expected both operations at all three lengths".into(),
            );
        }
    }
    // Validate the complete batch before appending to either artifact.
    let mut csv = csv::WriterBuilder::new()
        .has_headers(args.0.contains_key("--write-header"))
        .from_writer(Vec::new());
    let mut jsonl = Vec::new();
    for record in &records {
        csv.serialize(record)?;
        serde_json::to_writer(&mut jsonl, record)?;
        jsonl.push(b'\n');
    }
    let csv = csv.into_inner()?;
    for (path, bytes) in [(csv_path, csv), (jsonl_path, jsonl)] {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?
            .write_all(&bytes)?;
    }
    println!(
        "extracted {} galois_backend estimates for {stage}",
        records.len()
    );
    Ok(())
}

/// Recompute the seven Classic Criterion means used for the 9.2.0 comparison.
pub(crate) fn replay_classic(args: &Args) -> Result<bool> {
    use serde_json::json;
    const CASES: [&str; 7] = [
        "classic/4x2/128/encode",
        "classic/10x4/1048589/verify",
        "classic_corrupt/10x4/1048589/head",
        "classic_corrupt/10x4/1048589/tail",
        "classic_update/4x2/65536/dense",
        "classic_update/4x2/65536/middle",
        "classic_update/4x2/65536/unchanged",
    ];
    #[derive(serde::Deserialize)]
    struct Benchmark {
        full_id: String,
        directory_name: String,
    }
    #[derive(serde::Deserialize)]
    struct Sample {
        iters: [f64; 20],
        times: [f64; 20],
    }
    let root = Path::new(args.required("--input")?);
    if artifact::criterion_files(root)?.len() != CASES.len() * abba::STAGES.len() {
        return Err("expected exactly seven Classic cases in all four stages".into());
    }
    let mut cases = Vec::new();
    let mut stable = true;
    for id in CASES {
        let (group, op) = id.rsplit_once('/').expect("fixed Classic benchmark ID");
        let directory = format!("{}/{}", group.replace('/', "_"), op);
        let mut means = [0.; 4];
        for (i, stage) in abba::STAGES.iter().enumerate() {
            let dir = root.join(stage).join(&directory).join("new");
            let benchmark: Benchmark = artifact::read_json(&dir.join("benchmark.json"))?;
            if benchmark.full_id != id || benchmark.directory_name != directory {
                return Err(format!("incorrect identity for {stage}/{id}").into());
            }
            let sample: Sample = artifact::read_json(&dir.join("sample.json"))?;
            let mut total = 0.;
            for (time, count) in sample.times.into_iter().zip(sample.iters) {
                if count < 1. || count.fract() != 0. || time <= 0. {
                    return Err(format!("invalid sample in {stage}/{id}").into());
                }
                total += time / count;
            }
            let [mean, _, _] = artifact::criterion_mean(&dir.join("estimates.json"))?;
            if (total / 20. - mean).abs() > mean * 1e-9 {
                return Err(format!("sample mean mismatch in {stage}/{id}").into());
            }
            means[i] = mean;
        }
        let [a1, b1, b2, a2] = means;
        let drift = [(a2 - a1) / a1, (b2 - b1) / b1];
        let delta = (b1 / 2. + b2 / 2.) / (a1 / 2. + a2 / 2.) - 1.;
        if !delta.is_finite() || drift.iter().any(|d| !d.is_finite()) {
            return Err("nonfinite Classic comparison".into());
        }
        let passed = drift.iter().all(|d| d.abs() <= 0.05);
        stable &= passed;
        cases.push(json!({"id":id,"mean_ns":means,"drift":drift,"stable":passed,"delta":delta}));
    }
    if !stable {
        for case in &mut cases {
            case["delta"] = serde_json::Value::Null;
        }
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({"schema":"classic-seven-v1",
        "release_approval":false,"phase_order":abba::STAGES,"stable":stable,"cases":cases}))?
    );
    Ok(stable)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn xor_operation_is_not_mistaken_for_mul_slice() {
        assert_eq!(
            abba::operation("galois_mul_slice_xor_neon_override_auto"),
            Some(("mul_slice_xor", "neon_override_auto"))
        );
        assert_eq!(
            abba::operation("galois_mul_slice_neon_override_auto"),
            Some(("mul_slice", "neon_override_auto"))
        );
        assert_eq!(abba::operation("unrelated"), None);
    }
}
