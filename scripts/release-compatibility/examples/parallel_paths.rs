//! Same-input Classic comparisons. Each pair is independent of the release gate.
use codec_new::{VerifyWorkspace, galois_8 as gf};
use serde_json::{Value, json};
use std::{hint::black_box, time::Instant};

const PHASES: [&str; 4] = ["A1", "B1", "B2", "A2"];

fn batch(run: &mut impl FnMut(bool), b: bool, count: u64) -> u64 {
    let start = Instant::now();
    for _ in 0..count {
        run(b);
    }
    start
        .elapsed()
        .as_nanos()
        .try_into()
        .expect("batch fits u64")
}

fn quality(samples: &[[u64; 9]; 4]) -> ([u64; 4], bool) {
    let mut ok = true;
    let medians = samples.map(|mut times| {
        times.sort_unstable();
        ok &=
            times[0] >= 100_000_000 && u128::from(times[7] - times[1]) * 10 <= u128::from(times[4]);
        times[4]
    });
    let [a1, b1, b2, a2] = medians;
    for (first, last) in [(a1, a2), (b1, b2)] {
        ok &= u128::from(first.abs_diff(last)) * 20 <= u128::from(first);
    }
    (medians, ok)
}

fn compare(name: &str, mut run: impl FnMut(bool), check: bool) -> Value {
    run(false);
    run(true);
    if check {
        return Value::Null;
    }
    let mut count = 1;
    loop {
        let fast = batch(&mut run, false, count).min(batch(&mut run, true, count));
        if fast >= 10_000_000 {
            count = (count * 135_000_000).div_ceil(fast).max(1);
            break;
        }
        count *= 2;
        assert!(count <= 1 << 25, "calibration exceeded iteration bound");
    }
    let mut warmups = [[0; 3]; 4];
    let samples = std::array::from_fn(|i| {
        let b = PHASES[i].starts_with('B');
        warmups[i] = std::array::from_fn(|_| batch(&mut run, b, count));
        std::array::from_fn(|_| batch(&mut run, b, count))
    });
    let (medians, ok) = quality(&samples);
    let ns = medians.map(|m| m as f64 / count as f64);
    let [a1, b1, b2, a2] = ns;
    json!({"comparison":name,"iterations":count,"warmup_ns":warmups,"samples_ns":samples,
        "ns_per_call":ns,"stable":ok,"b_over_a":ok.then_some((b1+b2)/(a1+a2))})
}

fn classic(data: usize, parity: usize, len: usize, check: bool) -> Result<Value, codec_new::Error> {
    let rs = gf::ReedSolomon::new(data, parity)?;
    let decision = rs.parallel_policy(len, parity);
    let mut shards: Vec<Vec<u8>> = (0..data + parity)
        .map(|i| {
            (0..len)
                .map(|j| ((j * 31 + i * 17) ^ (j >> 8)) as u8)
                .collect()
        })
        .collect();
    rs.encode(&mut shards)?;
    let reference = shards[data..].to_vec();
    for shard in &mut shards[data..] {
        shard.fill(0);
    }
    rs.encode_par(&mut shards)?;
    assert!(shards[data..] == reference, "parallel parity mismatch");
    let mut pairs = vec![compare(
        "encode/encode_par",
        |b| {
            if b {
                rs.encode_par(black_box(&mut shards))
            } else {
                rs.encode(black_box(&mut shards))
            }
            .expect("valid encode")
        },
        check,
    )];
    assert!(shards[data..] == reference, "timed parity mismatch");
    let mut workspace = VerifyWorkspace::new(&rs, len);
    for valid in [true, false] {
        if !valid {
            shards[data][0] ^= 1;
        }
        assert_eq!(rs.verify(&shards)?, valid);
        assert_eq!(rs.verify_par(&shards)?, valid);
        assert_eq!(
            rs.verify_with_workspace_par(&shards, &mut workspace)?,
            valid
        );
        let name = if valid {
            "verify/verify_par"
        } else {
            "head/head_par"
        };
        pairs.push(compare(
            name,
            |b| {
                let result = if b {
                    rs.verify_par(black_box(&shards))
                } else {
                    rs.verify(black_box(&shards))
                };
                black_box(result.expect("valid verification layout"));
            },
            check,
        ));
        if valid {
            pairs.push(compare(
                "verify_par/verify_with_workspace_par",
                |b| {
                    let result = if b {
                        rs.verify_with_workspace_par(black_box(&shards), &mut workspace)
                    } else {
                        rs.verify_par(black_box(&shards))
                    };
                    black_box(result.expect("valid workspace layout"));
                },
                check,
            ));
        }
    }
    Ok(
        json!({"data":data,"parity":parity,"length":len,"use_parallel":decision.use_parallel,
       "jobs":decision.jobs,"chunk_len":decision.chunk_len,"pairs":pairs}),
    )
}

fn kernel(check: bool) -> Value {
    use codec_old::galois_8 as old;
    let backend = gf::active_backend_name();
    let requested = std::env::var("RSE_BACKEND_OVERRIDE").expect("explicit SIMD override required");
    assert_eq!(backend, requested);
    assert_eq!(backend, old::active_backend_name());
    let len = match backend {
        "rust-avx2" | "rust-gfni-avx512" => 1 << 20,
        "rust-neon" => 4 << 20,
        _ => panic!("unsupported diagnostic backend"),
    };
    let src: Vec<u8> = (0..len).map(|j| ((j * 31) ^ (j >> 8)) as u8).collect();
    let mut dst = vec![0x5a; len];
    let xor = backend == "rust-gfni-avx512";
    let old_mul = if xor {
        old::mul_slice_xor
    } else {
        old::mul_slice
    };
    let new_mul = if xor {
        gf::mul_slice_xor
    } else {
        gf::mul_slice
    };
    let coeff = if xor { 91 } else { 173 };
    old_mul(coeff, &src, &mut dst);
    let expected = dst.clone();
    dst.fill(0x5a);
    new_mul(coeff, &src, &mut dst);
    assert!(dst == expected, "kernel mismatch");
    // Keep the input and output addresses identical across both library versions.
    let pair = compare(
        "9.0.0/9.2.1",
        |b| {
            let op = if b { new_mul } else { old_mul };
            op(coeff, black_box(&src), black_box(&mut dst));
        },
        check,
    );
    json!({"length":len,"xor":xor,"pair":pair})
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mode = std::env::args()
        .nth(1)
        .ok_or("use --check, --classic or --kernel")?;
    let check = mode == "--check";
    if !check && cfg!(debug_assertions) {
        return Err("use a release build for timing".into());
    }
    let results = match mode.as_str() {
        "--classic" | "--check" => json!([
            classic(4, 2, 65536, check)?,
            classic(10, 4, 1048589, check)?
        ]),
        "--kernel" => kernel(false),
        _ => return Err("unknown diagnostic mode".into()),
    };
    if !check {
        println!(
            "{}",
            json!({"schema":"classic-comparison-v1","arch":std::env::consts::ARCH,
            "backend":gf::active_backend_name(),"logical_cpus":std::thread::available_parallelism()?.get(),
            "phase_order":PHASES,"results":results,"release_approval":false})
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_short_wide_and_drifting_pairs() {
        let mut times = [[100_000_000; 9]; 4];
        times[3] = [105_000_000; 9];
        times[1][7..].fill(110_000_000);
        assert!(quality(&times).1);
        for (stage, start, ns) in [
            (0, 8, 99_999_999),
            (1, 7, 110_000_001),
            (2, 0, 105_000_001),
            (3, 0, 105_000_001),
        ] {
            let mut bad = times;
            bad[stage][start..].fill(ns);
            assert!(!quality(&bad).1);
        }
    }
}
