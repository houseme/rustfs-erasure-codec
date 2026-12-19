//! Wire format shared by the standalone Linux worker and offline replay.
use serde::{Deserialize, Serialize};

pub const SCHEMA: &str = "gf8-isa-screen-v1";
pub const STAGES: [&str; 4] = ["A1", "B1", "B2", "A2"];
pub const CASES: [(&str, usize); 9] = [
    ("mul_slice", 65536),
    ("mul_slice_xor", 65536),
    ("mul_slice", 1048576),
    ("mul_slice_xor", 1048576),
    ("mul_slice", 4194304),
    ("mul_slice_xor", 4194304),
    ("encode", 65536),
    ("verify", 65536),
    ("reconstruct_data", 65536),
];

/// Keep every supported override and expose the chosen automatic route separately.
pub fn backends(arch: &str, features: &[String]) -> Vec<&'static str> {
    let has = |name| features.iter().any(|v| v == name);
    let mut names = vec!["scalar"];
    match arch {
        "x86_64" => {
            let wide = has("avx512f") && has("avx512bw");
            for (name, supported) in [
                ("rust-ssse3", has("ssse3")),
                ("rust-avx512", wide),
                ("rust-avx2", has("avx2")),
                ("rust-gfni-avx2", has("gfni") && has("avx2")),
                ("rust-gfni-avx512", has("gfni") && wide),
            ] {
                if supported {
                    names.push(name);
                }
            }
        }
        "aarch64" if has("neon") => names.push("rust-neon"),
        "aarch64" => {}
        _ => return vec![],
    }
    names.push("auto");
    names
}

pub fn active<'a>(requested: &'a str, names: &[&'a str]) -> &'a str {
    match if requested == "auto" {
        names[names.len() - 2]
    } else {
        requested
    } {
        "scalar" => "scalar-rust",
        other => other,
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub schema: String,
    pub revision: String,
    pub arch: String,
    pub features: Vec<String>,
    pub cpu: u32,
    pub campaigns: Vec<Campaign>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Campaign {
    pub requested: String,
    pub baseline_backend: String,
    pub candidate_backend: String,
    pub rows: Vec<Row>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub operation: String,
    pub length: usize,
    pub iterations: u64,
    pub phases: [Phase; 4],
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phase {
    pub stage: String,
    pub warmup_ns: [u64; 3],
    pub samples_ns: [u64; 9],
}
