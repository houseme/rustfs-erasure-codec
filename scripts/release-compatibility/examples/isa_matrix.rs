//! Run each backend in a fresh process because the codec caches runtime dispatch.
#[path = "../../../xtask/src/isa/contract.rs"]
mod contract;
use contract::{CASES, Campaign, Capture, Phase, Row, SCHEMA, STAGES, active, backends};
use std::{env, fs, hint::black_box, process::Command, time::Instant};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn features() -> Vec<String> {
    #[cfg(target_arch = "x86_64")]
    let flags = [
        ("ssse3", std::is_x86_feature_detected!("ssse3")),
        ("avx2", std::is_x86_feature_detected!("avx2")),
        ("avx512f", std::is_x86_feature_detected!("avx512f")),
        ("avx512bw", std::is_x86_feature_detected!("avx512bw")),
        ("gfni", std::is_x86_feature_detected!("gfni")),
    ];
    #[cfg(target_arch = "aarch64")]
    let flags = [
        ("neon", std::arch::is_aarch64_feature_detected!("neon")),
        ("sve", std::arch::is_aarch64_feature_detected!("sve")),
        ("sve2", std::arch::is_aarch64_feature_detected!("sve2")),
    ];
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    let flags: [(&str, bool); 0] = [];
    flags
        .into_iter()
        .filter(|v| v.1)
        .map(|v| v.0.to_owned())
        .collect()
}

fn pinned_cpu() -> Result<u32> {
    let status = fs::read_to_string("/proc/self/status")?;
    let allowed = status
        .lines()
        .find_map(|line| line.strip_prefix("Cpus_allowed_list:"))
        .ok_or("missing Linux affinity")?;
    allowed
        .trim()
        .parse()
        .map_err(|_| "pin the worker to exactly one CPU with taskset -c".into())
}

fn batch(operation: &mut dyn FnMut(), count: u64) -> u64 {
    let start = Instant::now();
    for _ in 0..count {
        operation();
    }
    start
        .elapsed()
        .as_nanos()
        .try_into()
        .expect("interval fits u64 nanoseconds")
}

fn measure(mut a: impl FnMut(), mut b: impl FnMut(), check: bool) -> Option<(u64, [Phase; 4])> {
    a();
    b();
    if check {
        return None;
    }
    // Calibrate both versions before A1. Freeze a common count for all four phases.
    let mut count = 1;
    loop {
        let fastest = batch(&mut a, count).min(batch(&mut b, count));
        if fastest >= 10_000_000 {
            count = (count * 130_000_000).div_ceil(fastest).max(1);
            break;
        }
        count *= 2;
        assert!(count <= 1 << 25, "calibration exceeded iteration bound");
    }
    let phases = STAGES.map(|stage| {
        let op: &mut dyn FnMut() = if stage.starts_with('A') {
            &mut a
        } else {
            &mut b
        };
        Phase {
            stage: stage.to_owned(),
            warmup_ns: std::array::from_fn(|_| batch(op, count)),
            samples_ns: std::array::from_fn(|_| batch(op, count)),
        }
    });
    Some((count, phases))
}

fn input(len: usize) -> Vec<u8> {
    let mut state = 0x00ec_5eed_2026_0524_u64;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect()
}

fn run_case(op: &str, len: usize, check: bool) -> Option<Row> {
    use codec_new::galois_8 as new;
    use codec_old::galois_8 as old;
    let measured = if matches!(op, "mul_slice" | "mul_slice_xor") {
        let src = input(len);
        let xor = op == "mul_slice_xor";
        let coeff = if xor { 91 } else { 173 };
        let mut a = vec![0x5a; len];
        let mut b = a.clone();
        let mul_a = if xor {
            old::mul_slice_xor
        } else {
            old::mul_slice
        };
        let mul_b = if xor {
            new::mul_slice_xor
        } else {
            new::mul_slice
        };
        mul_a(coeff, &src, &mut a);
        mul_b(coeff, &src, &mut b);
        assert!(a == b, "kernel mismatch");
        assert!(
            src.iter()
                .zip(&a)
                .all(|(&x, &y)| new::mul(coeff, x) ^ if xor { 0x5a } else { 0 } == y),
            "scalar oracle failed"
        );
        measure(
            || mul_a(coeff, black_box(&src), black_box(&mut a)),
            || mul_b(coeff, black_box(&src), black_box(&mut b)),
            check,
        )
    } else {
        let old = old::ReedSolomon::new(4, 2).expect("valid classic layout");
        let new = new::ReedSolomon::new(4, 2).expect("valid classic layout");
        let mut a: Vec<Vec<u8>> = input(6 * len)
            .chunks_exact(len)
            .map(<[u8]>::to_vec)
            .collect();
        let mut b = a.clone();
        old.encode(&mut a).expect("old encode");
        new.encode(&mut b).expect("new encode");
        assert!(a == b, "incompatible parity");
        assert!(
            old.verify(&b).expect("old verification") && new.verify(&a).expect("new verification")
        );
        match op {
            "encode" => measure(
                || old.encode(black_box(&mut a)).expect("old encode"),
                || new.encode(black_box(&mut b)).expect("new encode"),
                check,
            ),
            "verify" => {
                a[5][len - 1] ^= 1;
                assert!(
                    !old.verify(&a).expect("old corruption check")
                        && !new.verify(&a).expect("new corruption check")
                );
                a[5][len - 1] ^= 1;
                measure(
                    || {
                        black_box(old.verify(black_box(&a)).expect("old verify"));
                    },
                    || {
                        black_box(new.verify(black_box(&b)).expect("new verify"));
                    },
                    check,
                )
            }
            "reconstruct_data" => {
                let expected = a[0].clone();
                let mut a: Vec<_> = a.into_iter().map(Some).collect();
                let mut b: Vec<_> = b.into_iter().map(Some).collect();
                let result = measure(
                    || {
                        a[0] = None;
                        old.reconstruct_data(black_box(&mut a))
                            .expect("old recovery");
                    },
                    || {
                        b[0] = None;
                        new.reconstruct_data(black_box(&mut b))
                            .expect("new recovery");
                    },
                    check,
                );
                assert!(
                    a[0].as_ref() == Some(&expected),
                    "old data recovery mismatch"
                );
                assert!(
                    b[0].as_ref() == Some(&expected),
                    "new data recovery mismatch"
                );
                result
            }
            _ => unreachable!("fixed GF8 cases"),
        }
    };
    measured.map(|(iterations, phases)| Row {
        operation: op.to_owned(),
        length: len,
        iterations,
        phases,
    })
}

fn main() -> Result<()> {
    let arch = env::consts::ARCH;
    let features = features();
    let names = backends(arch, &features);
    if names.len() < 3 {
        return Err("requires a supported SIMD backend on x86_64 or aarch64".into());
    }
    let args: Vec<_> = env::args().skip(1).collect();
    let check = args.first().is_some_and(|v| v == "--check");
    if args.len() == 2 && args[1] == "--worker" {
        let requested = env::var("RSE_BACKEND_OVERRIDE")?;
        if !names.contains(&requested.as_str()) {
            return Err("unsupported override".into());
        }
        let expected = active(&requested, &names);
        let a = codec_old::galois_8::active_backend_name();
        let b = codec_new::galois_8::active_backend_name();
        if a != expected || b != expected {
            return Err(format!("override {requested}: got {a} / {b}, expected {expected}").into());
        }
        if !check && pinned_cpu()? != args[0].parse::<u32>()? {
            return Err("worker affinity changed".into());
        }
        let rows = CASES
            .into_iter()
            .filter_map(|(op, len)| run_case(op, len, check))
            .collect();
        serde_json::to_writer(
            std::io::stdout(),
            &Campaign {
                requested,
                baseline_backend: a.into(),
                candidate_backend: b.into(),
                rows,
            },
        )?;
        return Ok(());
    }
    if !(check && args.len() == 1 || args.len() == 2 && args[0] == "--capture") {
        return Err("usage: isa_matrix --check | --capture NEW-RAW.json".into());
    }
    let revision = option_env!("RSE_ISA_REVISION").unwrap_or_default();
    let cpu = if check { 0 } else { pinned_cpu()? };
    let output = if check {
        None
    } else {
        if cfg!(debug_assertions)
            || revision.len() != 40
            || !revision.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(
                "build --release with RSE_ISA_REVISION set to the measured codec commit".into(),
            );
        }
        Some(fs::File::create_new(&args[1])?)
    };
    let mut campaigns = Vec::new();
    for requested in &names {
        eprintln!("{arch}: {requested} -> {}", active(requested, &names));
        let child = Command::new(env::current_exe()?)
            .env("RSE_BACKEND_OVERRIDE", requested)
            .env("RAYON_NUM_THREADS", "1")
            .arg(if check {
                "--check".to_owned()
            } else {
                cpu.to_string()
            })
            .arg("--worker")
            .stderr(std::process::Stdio::inherit())
            .output()?;
        if !child.status.success() {
            return Err(format!("{requested} worker failed").into());
        }
        campaigns.push(serde_json::from_slice(&child.stdout)?);
    }
    if let Some(file) = output {
        serde_json::to_writer(
            &file,
            &Capture {
                schema: SCHEMA.into(),
                revision: revision.into(),
                arch: arch.into(),
                features,
                cpu,
                campaigns,
            },
        )?;
        file.sync_all()?;
    }
    Ok(())
}
