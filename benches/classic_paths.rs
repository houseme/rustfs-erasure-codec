//! Keep fixtures and reference encoding outside the timed operations.
mod common;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use rustfs_erasure_codec::{CodecOptions, galois_8::ReedSolomon};
use std::hint::black_box;

fn classic_paths(c: &mut Criterion) {
    for (data, parity, len) in [
        (4, 2, 128),
        (4, 2, 64 * 1024),
        (10, 4, 1024 * 1024 + 13),
        (8, 1, 1024 * 1024 + 13),
    ] {
        let codec = ReedSolomon::with_options(
            data,
            parity,
            CodecOptions::builder().fast_one_parity(parity == 1).build(),
        )
        .unwrap();
        let mut shards = common::make_full_shards(common::BASE_SEED, data, parity, len);
        codec.encode(&mut shards).unwrap();
        let mut group = c.benchmark_group(format!("classic/{data}x{parity}/{len}"));
        group.throughput(Throughput::Bytes((data * len) as u64));
        group.bench_function("encode", |b| {
            b.iter(|| codec.encode(black_box(&mut shards)).unwrap())
        });
        assert!(codec.verify(&shards).unwrap());
        group.bench_function("verify", |b| {
            b.iter(|| black_box(codec.verify(black_box(&shards)).unwrap()))
        });
        group.bench_function("verify_opt", |b| {
            b.iter(|| black_box(codec.verify_opt(black_box(&shards)).unwrap()))
        });
        group.finish();

        // Early exits process different amounts of data, so report only latency.
        let mut group = c.benchmark_group(format!("classic_corrupt/{data}x{parity}/{len}"));
        for (name, row, offset) in [("head", data, 0), ("tail", data + parity - 1, len - 1)] {
            shards[row][offset] ^= 1;
            assert!(!codec.verify(&shards).unwrap());
            group.bench_function(name, |b| {
                b.iter(|| black_box(codec.verify(black_box(&shards)).unwrap()))
            });
            shards[row][offset] ^= 1;
        }
        group.finish();

        let mut group = c.benchmark_group(format!("classic_update/{data}x{parity}/{len}"));
        let (original, original_parity) = shards.split_at(data);
        let inputs: Vec<_> = original.iter().map(Vec::as_slice).collect();
        for (name, range) in [
            ("unchanged", 0..0),
            ("head", 0..1),
            ("middle", len / 2..len / 2 + 1),
            ("tail", len - 1..len),
            ("dense", 0..len),
        ] {
            let mut replacement = original[0].clone();
            for byte in &mut replacement[range] {
                *byte ^= 0x5a;
            }
            let mut updated = inputs.clone();
            updated[0] = &replacement;
            let mut forward = vec![None; data];
            forward[0] = Some(replacement.as_slice());
            let mut reverse = vec![None; data];
            reverse[0] = Some(inputs[0]);
            let mut expected = original_parity.to_vec();
            codec.encode_sep(&updated, &mut expected).unwrap();
            let mut output = original_parity.to_vec();
            codec.update(&inputs, &forward, &mut output).unwrap();
            assert_eq!(output, expected);
            let mut applied = true;
            group.bench_function(name, |b| {
                b.iter(|| {
                    let (old, changes) = if applied {
                        (&updated, &reverse)
                    } else {
                        (&inputs, &forward)
                    };
                    codec
                        .update(black_box(old), black_box(changes), black_box(&mut output))
                        .unwrap();
                    applied = !applied;
                })
            });
            assert_eq!(output, if applied { &expected } else { original_parity });
        }
        group.finish();
    }
}

criterion_group!(benches, classic_paths);
criterion_main!(benches);
