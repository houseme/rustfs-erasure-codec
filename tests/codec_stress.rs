//! Concurrent end-to-end correctness under changing layouts and erasures.
#![cfg(feature = "std")]

use rand::{Rng, RngExt, SeedableRng, rngs::SmallRng};
use rustfs_erasure_codec::{
    CodecFamily, CodecOptions, Error, VerifyWorkspace,
    galois_8::{ReedSolomon, active_backend_name},
};
use std::{sync::Barrier, thread, time::Instant};

const DEFAULT_SEED: u64 = 0xec_5eed;

fn exercise(
    codec: &ReedSolomon,
    workspace: &mut VerifyWorkspace<rustfs_erasure_codec::galois_8::Field>,
    rng: &mut SmallRng,
    len: usize,
    round: usize,
) {
    let k = codec.data_shard_count();
    let p = codec.parity_shard_count();
    let mut shards = vec![vec![0; len]; k + p];
    for shard in &mut shards[..k] {
        rng.fill_bytes(shard);
    }
    codec.encode_opt(&mut shards).unwrap();
    if codec.codec_family() == CodecFamily::Classic {
        let (data, parity) = shards.split_at_mut(k);
        let index = rng.random_range(0..k);
        let mut replacement = data[index].clone();
        let offset = rng.random_range(0..len);
        let width = [1, 257, 4096, len][round % 4];
        let start = offset.min(len.saturating_sub(width));
        for byte in &mut replacement[start..(start + width).min(len)] {
            *byte ^= 0x5a;
        }
        let inputs: Vec<_> = data.iter().map(Vec::as_slice).collect();
        let mut changes = vec![None; k];
        changes[index] = Some(replacement.as_slice());
        codec.update(&inputs, &changes, parity).unwrap();
        data[index] = replacement;
        let mut expected = vec![vec![0; len]; p];
        codec.encode_sep(data, &mut expected).unwrap();
        assert!(
            parity == expected,
            "update mismatch at round {round}, len={len}"
        );
    }

    assert!(codec.verify_with_workspace_opt(&shards, workspace).unwrap());
    let row = rng.random_range(k..k + p);
    let offset = rng.random_range(0..len);
    shards[row][offset] ^= 1;
    assert!(!codec.verify(&shards).unwrap());
    assert!(!codec.verify_opt(&shards).unwrap());
    shards[row][offset] ^= 1;

    // Rotate through single, mixed and maximum recoverable erasures. Exercise
    // shared inverse-cache eviction while every worker owns its destinations.
    let mut slots: Vec<_> = shards.iter().cloned().map(Some).collect();
    let missing = 1 + round % p;
    let first = rng.random_range(0..k);
    for i in 0..missing {
        slots[(first + i) % k] = None;
    }
    if missing < p && (round / p) % 2 == 1 {
        slots[row] = None;
    }
    codec.reconstruct_opt(&mut slots).unwrap();
    for (index, (actual, expected)) in slots.iter().zip(&shards).enumerate() {
        assert!(
            actual.as_ref() == Some(expected),
            "round {round}, shard {index}, len={len}"
        );
    }
    for slot in &mut slots[..=p] {
        *slot = None;
    }
    assert_eq!(
        codec.reconstruct_opt(&mut slots),
        Err(Error::TooFewShardsPresent)
    );
    assert!(slots[..=p].iter().all(Option::is_none));
    for (index, (actual, expected)) in slots.iter().zip(&shards).enumerate().skip(p + 1) {
        assert!(
            actual.as_ref() == Some(expected),
            "failed recovery changed shard {index} at round {round}, len={len}"
        );
    }
    let memory = codec.reconstruction_cache_memory();
    assert!(memory.entries <= codec.inversion_cache_capacity());
    assert!(memory.retained_bytes <= memory.max_bytes);
}

fn run(workers: usize, rounds: usize, sizes: &[usize], seed: u64) {
    let codecs: Vec<_> = [
        (CodecFamily::Classic, 10, 4),
        (CodecFamily::Classic, 8, 1),
        (CodecFamily::LeopardGF8, 4, 2),
        (CodecFamily::LeopardGF16, 6, 3),
    ]
    .into_iter()
    .filter(|(family, _, _)| *family != CodecFamily::LeopardGF16 || cfg!(target_endian = "little"))
    .map(|(family, data, parity)| {
        ReedSolomon::with_options(
            data,
            parity,
            CodecOptions::builder()
                .codec_family(family)
                .fast_one_parity(parity == 1)
                .inversion_cache_capacity(2)
                .max_parallel_jobs(2)
                .build(),
        )
        .unwrap()
    })
    .collect();
    eprintln!("starting codec stress: seed={seed} workers={workers} sizes={sizes:?}");
    let start = Barrier::new(workers);
    let now = Instant::now();
    thread::scope(|scope| {
        for worker in 0..workers {
            let codecs = &codecs;
            let start = &start;
            scope.spawn(move || {
                let mut rng = SmallRng::seed_from_u64(seed.wrapping_add(worker as u64));
                let mut workspace = VerifyWorkspace::new(&codecs[0], 1);
                start.wait();
                for round in 0..rounds {
                    let codec = &codecs[round % codecs.len()];
                    let cycle = round / codecs.len();
                    let len = sizes[(cycle + worker) % sizes.len()]
                        .next_multiple_of(codec.shard_size_multiple());
                    exercise(codec, &mut workspace, &mut rng, len, cycle + worker);
                }
            });
        }
    });
    let memory = codecs[0].reconstruction_cache_memory();
    assert!(memory.entries > 0);
    #[cfg(feature = "benchmark-metrics")]
    {
        let stats = codecs[0].reconstruction_cache_stats();
        assert!(stats.requests > 0);
        assert_eq!(stats.requests, stats.hits + stats.misses);
        eprintln!("classic_cache={stats:?}");
    }
    eprintln!(
        "backend={} seed={seed} workers={workers} rounds_per_worker={rounds} elapsed={:?} classic_memory={memory:?}",
        active_backend_name(),
        now.elapsed()
    );
}

#[test]
fn shared_codecs_survive_mixed_operations() {
    run(3, 12, &[1, 257, 16 * 1024 + 1], DEFAULT_SEED);
}

#[test]
#[ignore = "sustained mixed workload, run in release mode"]
fn sustained_codec_stress() {
    let rounds = std::env::var("RSE_STRESS_ROUNDS")
        .map(|value| value.parse().expect("RSE_STRESS_ROUNDS must be an integer"))
        .unwrap_or(128);
    assert!(rounds > 0);
    let seed = std::env::var("RSE_STRESS_SEED")
        .map(|value| {
            value
                .parse()
                .expect("RSE_STRESS_SEED must be an unsigned integer")
        })
        .unwrap_or(DEFAULT_SEED);
    run(
        4,
        rounds,
        &[65, 513, 16_385, 65_537, 262_161, 1_048_589],
        seed,
    );
}
