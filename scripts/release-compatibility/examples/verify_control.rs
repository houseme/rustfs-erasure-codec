//! Native GF8 verification and slice-layout controls. Build the same source
//! against each side for --stage. --layout links both locked codec versions.
use codec_new::galois_8 as gf;
use codec_old::galois_8 as old;
use serde_json::{Value, json};
use std::{env, hint::black_box, time::Instant};

fn batch(count: u64, run: &mut impl FnMut()) -> u64 {
    let start = Instant::now();
    for _ in 0..count {
        run();
    }
    start
        .elapsed()
        .as_nanos()
        .try_into()
        .expect("batch fits u64")
}

fn sample(mut run: impl FnMut(), check: bool) -> Value {
    run();
    if check {
        return Value::Null;
    }
    let mut n = 1;
    loop {
        let elapsed = batch(n, &mut run);
        if elapsed >= 10_000_000 {
            n = (n * 140_000_000).div_ceil(elapsed).max(1);
            break;
        }
        n *= 2;
        assert!(n <= 1 << 26, "calibration did not converge");
    }
    let warmup_ns: [u64; 3] = std::array::from_fn(|_| batch(n, &mut run));
    let samples_ns: [u64; 9] = std::array::from_fn(|_| batch(n, &mut run));
    json!({"iterations":n,"warmup_ns":warmup_ns,"samples_ns":samples_ns})
}

fn verify(check: bool) -> Vec<Value> {
    let mut cases = Vec::new();
    for (data, parity, len) in [(4, 2, 65536), (10, 4, 1048589)] {
        let codec = gf::ReedSolomon::new(data, parity).expect("valid layout");
        let mut shards: Vec<Vec<u8>> = (0..data + parity)
            .map(|row| {
                (0..len)
                    .map(|i| ((i * 31 + row * 17) ^ (i >> 8)) as u8)
                    .collect()
            })
            .collect();
        codec.encode(&mut shards).expect("valid input");
        for (name, corrupt) in [
            ("valid", None),
            ("head", Some((data, 0))),
            ("middle", Some((data, len / 2))),
            ("tail", Some((data + parity - 1, len - 1))),
        ] {
            if let Some((row, pos)) = corrupt {
                shards[row][pos] ^= 1;
            }
            let expected = corrupt.is_none();
            assert_eq!(codec.verify(&shards), Ok(expected));
            let timing = sample(
                || {
                    let result = codec.verify_opt(black_box(&shards)).expect("valid layout");
                    assert_eq!(black_box(result), expected);
                },
                check,
            );
            cases.push(json!({"case":format!("{data}x{parity}-{len}-{name}"),"timing":timing}));
            if let Some((row, pos)) = corrupt {
                shards[row][pos] ^= 1;
            }
        }
    }
    cases
}

const PAGE: usize = 4096;
fn window(buf: &mut [u8], offset: usize, len: usize) -> &mut [u8] {
    let start = buf.as_ptr().align_offset(PAGE) + offset;
    &mut buf[start..start + len]
}

fn layouts(check: bool) -> Vec<Value> {
    let requested = env::var("RSE_BACKEND_OVERRIDE").expect("force a supported backend");
    assert_eq!(old::active_backend_name(), requested);
    assert_eq!(gf::active_backend_name(), requested);
    let len = if requested == "rust-neon" {
        4 << 20
    } else {
        1 << 20
    };
    let mut source = vec![0; len + 2 * PAGE];
    let mut first = vec![0; len + 2 * PAGE];
    let mut second = vec![0; len + 2 * PAGE];
    let mut cases = Vec::new();
    for (name, src_offset, left, right) in [
        ("shared", 0, 0, 0),
        ("unaligned", 1, 63, 63),
        ("forward", 0, 0, 64),
        ("reverse", 0, 64, 0),
    ] {
        let input = window(&mut source, src_offset, len);
        for (i, x) in input.iter_mut().enumerate() {
            *x = ((i * 31) ^ (i >> 8)) as u8;
        }
        for xor in [false, true] {
            let coeff = if xor { 91 } else { 173 };
            let a = if xor {
                old::mul_slice_xor
            } else {
                old::mul_slice
            };
            let b = if xor {
                gf::mul_slice_xor
            } else {
                gf::mul_slice
            };
            let mut phases = Vec::new();
            for stage in ["A1", "B1", "B2", "A2"] {
                let candidate = stage.starts_with('B');
                // Exchange the exact same two allocations AND their offsets.
                // Within a shared case both versions write to one address.
                let use_second = match name {
                    "forward" => candidate,
                    "reverse" => !candidate,
                    _ => false,
                };
                let allocation = if use_second { &mut second } else { &mut first };
                let dst = window(allocation, if candidate { right } else { left }, len);
                let op = if candidate { b } else { a };
                dst.fill(0x5a);
                op(coeff, input, dst);
                assert!(
                    input
                        .iter()
                        .zip(dst.iter())
                        .all(|(&x, &y)| gf::mul(coeff, x) ^ if xor { 0x5a } else { 0 } == y)
                );
                dst.fill(0x5a);
                let timing = sample(|| op(coeff, black_box(input), black_box(dst)), check);
                phases.push(json!({"stage":stage,"timing":timing}));
            }
            let operation = if xor { "mul_slice_xor" } else { "mul_slice" };
            cases.push(json!({"case":format!("{operation}-{len}-{name}"),"offsets":[src_offset,left,right],"phases":phases}));
        }
    }
    cases
}

fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    if cfg!(debug_assertions) && args.first().is_some_and(|arg| arg != "--check") {
        panic!("use a release build for timing");
    }
    let (kind, cases) = match args.as_slice() {
        [mode] if mode == "--check" => {
            verify(true);
            if env::var("RSE_BACKEND_OVERRIDE").is_ok_and(|s| s != "auto") {
                layouts(true);
            }
            return;
        }
        [mode] if mode == "--layout" => ("layout", layouts(false)),
        [mode, stage]
            if mode == "--stage" && ["A1", "B1", "B2", "A2"].contains(&stage.as_str()) =>
        {
            assert_eq!(
                option_env!("RSE_VERIFY_SIDE"),
                Some(&stage[..1]),
                "wrong source for this phase"
            );
            (stage.as_str(), verify(false))
        }
        _ => panic!("use --check, --stage A1|B1|B2|A2, or --layout"),
    };
    println!(
        "{}",
        json!({"schema":"gf8-verify-control-v1","kind":kind,"arch":env::consts::ARCH,
        "cpus":std::thread::available_parallelism().expect("CPU affinity").get(),
        "backend":gf::active_backend_name(),"cases":cases,"release_approval":false})
    );
}
