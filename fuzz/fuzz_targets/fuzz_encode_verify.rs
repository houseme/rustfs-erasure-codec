#![no_main]

use libfuzzer_sys::fuzz_target;
use rustfs_erasure_codec::galois_8::ReedSolomon;

fuzz_target!(|input: &[u8]| {
    let [data_shards, parity_shards, shard_size, runs, payload @ ..] = input else {
        return;
    };
    let (data_shards, parity_shards, shard_size) = (
        usize::from(*data_shards),
        usize::from(*parity_shards),
        usize::from(*shard_size),
    );
    let total = data_shards + parity_shards;
    let data_len = data_shards * shard_size;
    if data_shards == 0 || parity_shards == 0 || shard_size == 0 || total > 256 {
        return;
    }
    let Some(payload) = payload.get(..data_len) else {
        return;
    };

    let codec = ReedSolomon::new(data_shards, parity_shards).unwrap();
    let mut codeword = vec![0; total * shard_size];
    codeword[..data_len].copy_from_slice(payload);
    let mut shards: Vec<_> = codeword.chunks_exact_mut(shard_size).collect();
    let (data, parity) = shards.split_at_mut(data_shards);
    codec.encode_sep(data, parity).unwrap();
    assert!(codec.verify(&shards).unwrap());

    for round in 0..usize::from((*runs).clamp(1, 8)) {
        let shard = data_shards + round % parity_shards;
        let byte = round % shard_size;
        shards[shard][byte] ^= 1;
        assert!(!codec.verify(&shards).unwrap());
        shards[shard][byte] ^= 1;
    }
});
