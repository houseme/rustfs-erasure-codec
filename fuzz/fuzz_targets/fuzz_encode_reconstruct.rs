#![no_main]

use libfuzzer_sys::fuzz_target;
use rustfs_erasure_codec::galois_8::ReedSolomon;

fuzz_target!(|input: &[u8]| {
    let [
        data_shards,
        parity_shards,
        shard_size,
        runs,
        stride,
        missing,
        first,
        payload @ ..,
    ] = input
    else {
        return;
    };
    let (data_shards, parity_shards, shard_size) = (
        usize::from(*data_shards),
        usize::from(*parity_shards),
        usize::from(*shard_size),
    );
    let (stride, missing, first) = (
        usize::from(*stride),
        usize::from(*missing),
        usize::from(*first),
    );
    let total = data_shards + parity_shards;
    let data_len = data_shards * shard_size;
    if data_shards == 0
        || parity_shards == 0
        || shard_size == 0
        || stride == 0
        || missing > parity_shards
        || total > 256
    {
        return;
    }
    let Some(payload) = payload.get(..data_len) else {
        return;
    };

    let codec = ReedSolomon::new(data_shards, parity_shards).unwrap();
    let mut codeword = vec![0; total * shard_size];
    codeword[..data_len].copy_from_slice(payload);
    let mut expected = Vec::with_capacity(codeword.len());
    let mut shards: Vec<_> = codeword.chunks_exact_mut(shard_size).collect();
    codec.encode(&mut shards).unwrap();
    assert!(codec.verify(&shards).unwrap());
    for shard in &shards {
        expected.extend_from_slice(shard);
    }
    let mut slots: Vec<_> = shards.into_iter().map(|shard| (shard, true)).collect();

    for round in 0..usize::from((*runs).clamp(1, 8)) {
        for (_, present) in &mut slots {
            *present = true;
        }
        for i in 0..missing {
            let (shard, present) = &mut slots[(first + round + i * stride) % total];
            *present = false;
            shard.fill(0);
        }
        codec.reconstruct(&mut slots).unwrap();
        assert!(
            slots
                .iter()
                .zip(expected.chunks_exact(shard_size))
                .all(|((shard, _), original)| *shard == original),
            "reconstructed codeword differs at round {round}"
        );
    }
});
