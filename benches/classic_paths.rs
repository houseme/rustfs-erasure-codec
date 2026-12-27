//! Keep fixtures and reference encoding outside the timed operations.
mod common;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use rustfs_erasure_codec::{CodecOptions, ShardSlot, galois_8::ReedSolomon, galois_16};
use std::hint::black_box;

fn classic_setup(c: &mut Criterion) {
    let mut group = c.benchmark_group("classic_setup");
    for (data, parity) in [(4, 2), (10, 4), (64, 8)] {
        group.bench_function(format!("gf8/{data}x{parity}"), |b| {
            b.iter(|| ReedSolomon::new(black_box(data), black_box(parity)).unwrap())
        });
        group.bench_function(format!("gf16/{data}x{parity}"), |b| {
            b.iter(|| galois_16::ReedSolomon::new(black_box(data), black_box(parity)).unwrap())
        });
    }
    group.finish();
}

fn progressive_parity(c: &mut Criterion) {
    let mut group = c.benchmark_group("progressive_parity");
    for (data, parity, losses) in [(10, 4, 1), (32, 16, 0), (64, 8, 2), (128, 8, 4)] {
        let codec = ReedSolomon::new(data, parity).unwrap();
        let mut shards = common::make_full_shards(common::BASE_SEED, data, parity, 65);
        codec.encode(&mut shards).unwrap();
        let total = data + parity;
        let mask: Vec<_> = (0..total).map(|i| i >= losses).collect();
        let inputs: Vec<_> = (losses..losses + data)
            .step_by(8)
            .map(|start| {
                let mut input = vec![None; total];
                for i in start..(start + 8).min(losses + data) {
                    input[i] = Some(shards[i].clone());
                }
                input
            })
            .collect();
        let mut dst = vec![None; total];
        dst[total - 1] = Some(vec![0; 65]);
        let mut recover = || {
            dst[total - 1].as_mut().unwrap().fill(0);
            for input in &inputs {
                codec
                    .decode_idx(black_box(&mut dst), Some(&mask), input)
                    .unwrap();
            }
        };
        group.bench_function(format!("{data}x{parity}/missing{losses}"), |b| {
            b.iter(&mut recover)
        });
        recover();
        assert_eq!(dst[total - 1].as_ref(), Some(&shards[total - 1]));
    }
    group.finish();
}

fn classic_tail(c: &mut Criterion) {
    let codec = ReedSolomon::new(10, 4).unwrap();
    let mut group = c.benchmark_group("classic_tail");
    for len in [
        15, 16, 17, 31, 63, 64, 65, 127, 128, 129, 254, 255, 256, 257, 511, 512, 513, 4095, 4096,
        4097, 65536, 65549,
    ] {
        let mut shards = common::make_full_shards(common::BASE_SEED, 10, 4, len);
        codec.encode(&mut shards).unwrap();
        group.bench_function(format!("encode/{len}"), |b| {
            b.iter(|| codec.encode(black_box(&mut shards)).unwrap())
        });
        assert!(codec.verify(&shards).unwrap());
        let mut slots: Vec<_> = shards.iter().cloned().map(ShardSlot::new_present).collect();
        for losses in [1, 2] {
            for slot in &mut slots[..losses] {
                slot.as_inner_mut().fill(0xa5);
            }
            let mut recover = || {
                for slot in &mut slots[..losses] {
                    slot.mark_missing();
                }
                codec.reconstruct_data(black_box(&mut slots)).unwrap();
            };
            recover();
            group.bench_function(format!("recover{losses}/{len}"), |b| b.iter(&mut recover));
            for i in 0..losses {
                assert!(slots[i].is_present());
                assert_eq!(slots[i].as_inner(), &shards[i]);
            }
        }
    }
    for (k, p, lengths) in [
        (
            4,
            2,
            &[
                31, 32, 33, 63, 64, 65, 96, 127, 128, 129, 143, 144, 145, 191, 192, 193, 207, 208,
                209, 255, 256, 257, 319, 320, 321, 383, 384, 385, 447, 448, 449, 511, 512, 513,
            ][..],
        ),
        (8, 3, &[224, 225, 254, 255, 256, 257, 511, 512, 513][..]),
    ] {
        let codec = ReedSolomon::new(k, p).unwrap();
        for &len in lengths {
            let mut shards = common::make_full_shards(common::BASE_SEED, k, p, len);
            codec.encode(&mut shards).unwrap();
            group.bench_function(format!("encode{k}x{p}/{len}"), |b| {
                b.iter(|| codec.encode(black_box(&mut shards)).unwrap())
            });
            assert!(codec.verify(&shards).unwrap());
        }
    }
    group.finish();
}

fn classic_paths(c: &mut Criterion) {
    for (data, parity, len) in [
        (4, 2, 64),
        (4, 2, 128),
        (4, 2, 192),
        (4, 2, 255),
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

criterion_group!(
    benches,
    classic_paths,
    classic_setup,
    progressive_parity,
    classic_tail
);
criterion_main!(benches);
