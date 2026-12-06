#[cfg(feature = "std")]
use std::io::{Cursor, ErrorKind, Write};

#[cfg(feature = "std")]
use rustfs_erasure_codec::Error;
#[cfg(feature = "std")]
use rustfs_erasure_codec::stream::{StreamErrorKind, StreamIoMode, StreamOptions, StreamWorkspace};
use rustfs_erasure_codec::{
    CodecFamily, CodecOptions, Field, LEOPARD_SHARD_MULTIPLE, LeopardMode, MatrixMode, galois_8,
    galois_16,
};

fn pattern_bytes(len: usize, seed: usize) -> Vec<u8> {
    (0..len)
        .map(|i| {
            (i.wrapping_mul(31)
                .wrapping_add(seed.wrapping_mul(17))
                .wrapping_add(7)) as u8
        })
        .collect()
}

#[cfg(feature = "std")]
struct FailingWriter {
    fail_after: usize,
    written: usize,
}

#[cfg(feature = "std")]
impl Write for FailingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.written >= self.fail_after {
            return Err(std::io::Error::new(
                ErrorKind::BrokenPipe,
                "injected write failure",
            ));
        }
        let allow = (self.fail_after - self.written).min(buf.len());
        self.written += allow;
        Ok(allow)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn shard_size_multiple_matches_codec_family() {
    let classic8 = galois_8::ReedSolomon::new(10, 4).unwrap();
    assert_eq!(classic8.shard_size_multiple(), 1);

    let classic16 = galois_16::ReedSolomon::new(10, 4).unwrap();
    assert_eq!(classic16.shard_size_multiple(), 1);

    let gf8 = galois_8::ReedSolomon::with_options(
        10,
        4,
        CodecOptions::builder()
            .codec_family(CodecFamily::LeopardGF8)
            .build(),
    )
    .unwrap();
    assert_eq!(gf8.shard_size_multiple(), LEOPARD_SHARD_MULTIPLE);

    let gf16 = galois_8::ReedSolomon::with_options(
        10,
        4,
        CodecOptions::builder()
            .codec_family(CodecFamily::LeopardGF16)
            .build(),
    )
    .unwrap();
    assert_eq!(gf16.shard_size_multiple(), LEOPARD_SHARD_MULTIPLE);

    let auto_gf16 = galois_8::ReedSolomon::with_options(
        254,
        3,
        CodecOptions::builder()
            .leopard_mode(LeopardMode::AsNeeded)
            .build(),
    )
    .unwrap();
    assert_eq!(auto_gf16.codec_family(), CodecFamily::LeopardGF16);
    assert_eq!(auto_gf16.shard_size_multiple(), LEOPARD_SHARD_MULTIPLE);
}

#[cfg(feature = "std")]
#[test]
fn join_to_writer_roundtrips_and_validates_errors() {
    let rs = galois_8::ReedSolomon::new(4, 2).unwrap();
    let payload = pattern_bytes(103, 3);
    let shards = rs.split(&payload).unwrap();

    // Exact length roundtrip.
    let mut out = Vec::new();
    let written = rs.join_to_writer(&mut out, &shards, payload.len()).unwrap();
    assert_eq!(written, payload.len());
    assert_eq!(out, payload);

    // Zero length writes nothing.
    let mut empty_out = Vec::new();
    let written = rs.join_to_writer(&mut empty_out, &shards, 0).unwrap();
    assert_eq!(written, 0);
    assert!(empty_out.is_empty());

    // out_len larger than available clamps to available bytes.
    let mut clamped_out = Vec::new();
    let available = shards[0].len() * shards.len();
    let written = rs
        .join_to_writer(&mut clamped_out, &shards, available + 50)
        .unwrap();
    assert_eq!(written, available);
    assert_eq!(&clamped_out[..payload.len()], payload.as_slice());

    // Wrong shard count fails before writing.
    let mut untouched = Vec::new();
    let err = rs
        .join_to_writer(&mut untouched, &shards[..3], payload.len())
        .unwrap_err();
    assert!(matches!(
        err.kind,
        StreamErrorKind::Codec(Error::TooFewDataShards)
    ));
    assert!(untouched.is_empty());

    // Unequal shard lengths fail before writing.
    let mut bad_shards = shards.clone();
    bad_shards[2].pop();
    let err = rs
        .join_to_writer(&mut untouched, &bad_shards, payload.len())
        .unwrap_err();
    assert!(matches!(
        err.kind,
        StreamErrorKind::Codec(Error::IncorrectShardSize)
    ));
    assert!(untouched.is_empty());

    // Write failure reports the offending shard index.
    let mut failing = FailingWriter {
        fail_after: shards[0].len() + 3,
        written: 0,
    };
    let err = rs
        .join_to_writer(&mut failing, &shards, payload.len())
        .unwrap_err();
    assert_eq!(err.shard_index, 1);
    assert!(matches!(err.kind, StreamErrorKind::Write(_)));
}

#[test]
fn par1_matrix_matches_spec_and_roundtrips() {
    let rs = galois_8::ReedSolomon::with_par1_matrix(4, 3, CodecOptions::default()).unwrap();

    let fmt = rs.encoding_format();
    // Top 4x4 is identity.
    for r in 0..4 {
        let row = fmt.matrix_row(r).unwrap();
        for (c, &val) in row.iter().enumerate() {
            assert_eq!(val, if r == c { 1 } else { 0 });
        }
    }
    // Parity rows match galExp(c + 1, r - data_shards).
    for p in 0..3 {
        let row = fmt.matrix_row(4 + p).unwrap();
        for (c, &val) in row.iter().enumerate() {
            let expected = galois_8::Field::exp((c + 1) as u8, p);
            assert_eq!(val, expected, "PAR1 mismatch at parity row {p}, col {c}");
        }
    }

    // Distinct encoding format identity from Vandermonde / Cauchy / JerasureLike.
    for other_mode in [
        MatrixMode::Vandermonde,
        MatrixMode::Cauchy,
        MatrixMode::JerasureLike,
    ] {
        let other = galois_8::ReedSolomon::with_options(
            4,
            3,
            CodecOptions::builder().matrix_mode(other_mode).build(),
        )
        .unwrap();
        assert_ne!(
            fmt.stable_id_bytes(),
            other.encoding_format().stable_id_bytes()
        );
    }

    // Encode, verify, and reconstruct.
    let mut shards: Vec<Vec<u8>> = (0..4).map(|i| pattern_bytes(512, i)).collect();
    shards.extend((0..3).map(|_| vec![0u8; 512]));
    rs.encode(&mut shards).unwrap();
    assert!(rs.verify(&shards).unwrap());

    let expected = shards.clone();
    let mut missing: Vec<Option<Vec<u8>>> = shards.into_iter().map(Some).collect();
    missing[0] = None;
    missing[2] = None;
    missing[5] = None;
    rs.reconstruct(&mut missing).unwrap();
    let rebuilt: Vec<Vec<u8>> = missing.into_iter().map(Option::unwrap).collect();
    assert_eq!(rebuilt, expected);

    // Also verify GF(2^16) classic PAR1 construction and roundtrip.
    let rs16 = galois_16::ReedSolomon::with_par1_matrix(3, 2, CodecOptions::default()).unwrap();
    let mut shards16: Vec<Vec<[u8; 2]>> = (0..3)
        .map(|s| {
            (0..32)
                .map(|i| [(s * 13 + i) as u8, (i * 7) as u8])
                .collect()
        })
        .collect();
    shards16.extend((0..2).map(|_| vec![[0u8; 2]; 32]));
    rs16.encode(&mut shards16).unwrap();
    assert!(rs16.verify(&shards16).unwrap());
}

#[test]
fn leopard_gf16_sparse_fft_pruning_matches_full_recovery_serial_and_parallel() {
    // Cover both odd log2(n) (with radix-2 final_stage, e.g. 64+16 => n=128)
    // and even log2(n) (pure radix-4, e.g. 160+32 => n=256), across both
    // single-chunk serial (shard_size = 4096) and multi-chunk parallel
    // (shard_size = 128 KiB) execution.
    let cases = [
        (64usize, 16usize, 4096usize, vec![0usize, 17, 63, 64, 79]),
        (64usize, 16usize, 128 * 1024, vec![1usize, 31, 65, 78]),
        (
            160usize,
            32usize,
            4096usize,
            vec![0usize, 80, 159, 160, 191],
        ),
    ];

    for (data_shards, parity_shards, shard_size, erasures) in cases {
        let total = data_shards + parity_shards;
        let rs = galois_8::ReedSolomon::with_options(
            data_shards,
            parity_shards,
            CodecOptions::builder()
                .codec_family(CodecFamily::LeopardGF16)
                .build(),
        )
        .unwrap();

        let mut shards: Vec<Vec<u8>> = (0..data_shards)
            .map(|i| pattern_bytes(shard_size, i + 1))
            .collect();
        shards.extend((0..parity_shards).map(|_| vec![0u8; shard_size]));
        rs.encode(&mut shards).unwrap();
        let original = shards.clone();

        // Test sparse single-target recovery for each erased index (both data and parity).
        for &target in &erasures {
            let mut damaged: Vec<Option<Vec<u8>>> = original.iter().cloned().map(Some).collect();
            for &idx in &erasures {
                damaged[idx] = None;
            }
            let mut required = vec![false; total];
            required[target] = true;

            rs.reconstruct_some(&mut damaged, &required).unwrap();
            assert_eq!(
                damaged[target].as_deref(),
                Some(original[target].as_slice()),
                "GF16 sparse recovery mismatch for ({data_shards}+{parity_shards}, len={shard_size}, target={target})"
            );
            for &idx in &erasures {
                if idx != target {
                    assert!(
                        damaged[idx].is_none(),
                        "unrequested shard {idx} should remain None"
                    );
                }
            }
        }
    }
}

#[cfg(feature = "std")]
#[test]
fn stream_split_encode_reconstruct_data_and_join_end_to_end() {
    let rs = galois_8::ReedSolomon::new(6, 3).unwrap();
    let payload = pattern_bytes(25_000, 11);
    let opts = StreamOptions {
        block_size: 4096,
        io_mode: StreamIoMode::Parallel,
    };

    // 1. split_stream
    let mut data_shards = vec![Vec::new(); 6];
    let mut src = Cursor::new(payload.as_slice());
    rs.split_stream(&mut src, &mut data_shards, payload.len() as u64, &opts)
        .unwrap();
    let expected_shard_len = payload.len().div_ceil(6);
    assert!(data_shards.iter().all(|s| s.len() == expected_shard_len));

    // 2. encode_stream using the published StreamOptions struct literal
    let mut data_readers: Vec<&[u8]> = data_shards.iter().map(Vec::as_slice).collect();
    let mut parity_shards = vec![Vec::new(); 3];
    rs.encode_stream(&mut data_readers, &mut parity_shards, &opts)
        .unwrap();

    // 3. reconstruct_data_stream_from with 2 missing data shards + 1 missing parity shard,
    //    passing data_shards-length writers slice (parity shard is not rebuilt).
    let mut readers: Vec<Option<&[u8]>> = vec![
        None,
        Some(data_shards[1].as_slice()),
        None,
        Some(data_shards[3].as_slice()),
        Some(data_shards[4].as_slice()),
        Some(data_shards[5].as_slice()),
        Some(parity_shards[0].as_slice()),
        None,
        Some(parity_shards[2].as_slice()),
    ];
    let mut writers: Vec<Option<Vec<u8>>> =
        vec![Some(Vec::new()), None, Some(Vec::new()), None, None, None];
    let rev_opts = StreamOptions::new()
        .with_block_size(4096)
        .with_io_mode(StreamIoMode::Serial);
    rs.reconstruct_data_stream_from(&mut readers, &mut writers, &rev_opts)
        .unwrap();

    assert_eq!(writers[0].as_deref(), Some(data_shards[0].as_slice()));
    assert_eq!(writers[2].as_deref(), Some(data_shards[2].as_slice()));

    // 4. join_stream back into original payload
    let mut joined_inputs: Vec<&[u8]> = vec![
        writers[0].as_deref().unwrap(),
        data_shards[1].as_slice(),
        writers[2].as_deref().unwrap(),
        data_shards[3].as_slice(),
        data_shards[4].as_slice(),
        data_shards[5].as_slice(),
    ];
    let mut joined = Vec::new();
    rs.join_stream(&mut joined, &mut joined_inputs, payload.len() as u64, &opts)
        .unwrap();
    assert_eq!(joined, payload);
}

#[cfg(feature = "std")]
#[test]
fn stream_split_leopard_alignment_and_short_io_errors() {
    let leopard = galois_8::ReedSolomon::with_options(
        4,
        2,
        CodecOptions::builder()
            .codec_family(CodecFamily::LeopardGF8)
            .build(),
    )
    .unwrap();
    let opts = StreamOptions::new().with_block_size(1024);

    // Empty payload still produces 64-byte aligned shards for Leopard.
    let mut empty_dst = vec![Vec::new(); 4];
    leopard
        .split_stream(&mut Cursor::new(&[][..]), &mut empty_dst, 0, &opts)
        .unwrap();
    assert!(
        empty_dst
            .iter()
            .all(|s| s.len() == LEOPARD_SHARD_MULTIPLE && s.iter().all(|&b| b == 0))
    );

    // Short reader during split_stream reports UnexpectedEof.
    let mut dst = vec![Vec::new(); 4];
    let err = leopard
        .split_stream(&mut Cursor::new(&[1u8, 2, 3][..]), &mut dst, 100, &opts)
        .unwrap_err();
    assert!(matches!(
        &err.kind,
        StreamErrorKind::Read(io_err) if io_err.kind() == ErrorKind::UnexpectedEof
    ));

    // Short shard readers during join_stream report UnexpectedEof.
    let mut short_shards: Vec<&[u8]> = vec![&[1, 2], &[3, 4], &[5, 6], &[7, 8]];
    let mut out = Vec::new();
    let err = leopard
        .join_stream(&mut out, &mut short_shards, 20, &opts)
        .unwrap_err();
    assert!(matches!(
        &err.kind,
        StreamErrorKind::Read(io_err) if io_err.kind() == ErrorKind::UnexpectedEof
    ));
}

#[cfg(feature = "std")]
#[test]
fn stream_workspace_alternates_all_and_data_only_and_parallel_blocks() {
    let rs = galois_8::ReedSolomon::new(4, 2).unwrap();
    // 512 KiB shard >= PARALLEL_MIN_SHARD_BYTES (256 KiB) exercises parallel block compute.
    let shard_len = 512 * 1024;
    let data: Vec<Vec<u8>> = (0..4).map(|i| pattern_bytes(shard_len, i + 1)).collect();
    let mut parity = vec![vec![0u8; shard_len]; 2];
    let data_refs: Vec<&[u8]> = data.iter().map(Vec::as_slice).collect();
    let mut parity_refs: Vec<&mut [u8]> = parity.iter_mut().map(Vec::as_mut_slice).collect();
    rs.encode_sep(&data_refs, &mut parity_refs).unwrap();

    let opts = StreamOptions::new()
        .with_block_size(512 * 1024)
        .with_io_mode(StreamIoMode::Serial);
    let mut workspace = StreamWorkspace::new();

    // First: data-only recovery with missing data[1] and parity[0].
    let mut readers_data: Vec<Option<&[u8]>> = vec![
        Some(data[0].as_slice()),
        None,
        Some(data[2].as_slice()),
        Some(data[3].as_slice()),
        None,
        Some(parity[1].as_slice()),
    ];
    let mut writers_data: Vec<Option<Vec<u8>>> =
        vec![None, Some(Vec::new()), None, None, None, None];
    rs.reconstruct_data_stream_from_with_workspace(
        &mut readers_data,
        &mut writers_data,
        &opts,
        &mut workspace,
    )
    .unwrap();
    assert_eq!(writers_data[1].as_deref(), Some(data[1].as_slice()));

    // Second: full recovery with the exact same missing pattern must NOT reuse the data-only plan.
    let mut readers_all: Vec<Option<&[u8]>> = vec![
        Some(data[0].as_slice()),
        None,
        Some(data[2].as_slice()),
        Some(data[3].as_slice()),
        None,
        Some(parity[1].as_slice()),
    ];
    let mut writers_all: Vec<Option<Vec<u8>>> =
        vec![None, Some(Vec::new()), None, None, Some(Vec::new()), None];
    rs.reconstruct_stream_from_with_workspace(
        &mut readers_all,
        &mut writers_all,
        &opts,
        &mut workspace,
    )
    .unwrap();
    assert_eq!(writers_all[1].as_deref(), Some(data[1].as_slice()));
    assert_eq!(writers_all[4].as_deref(), Some(parity[0].as_slice()));

    // Passing a parity writer to reconstruct_data_stream_from must fail with InvalidShardFlags.
    let mut bad_readers: Vec<Option<&[u8]>> = vec![
        Some(data[0].as_slice()),
        None,
        Some(data[2].as_slice()),
        Some(data[3].as_slice()),
        None,
        Some(parity[1].as_slice()),
    ];
    let mut bad_writers: Vec<Option<Vec<u8>>> =
        vec![None, Some(Vec::new()), None, None, Some(Vec::new()), None];
    let err = rs
        .reconstruct_data_stream_from_with_workspace(
            &mut bad_readers,
            &mut bad_writers,
            &opts,
            &mut workspace,
        )
        .unwrap_err();
    assert_eq!(err.shard_index, 4);
    assert!(matches!(
        err.kind,
        StreamErrorKind::Codec(Error::InvalidShardFlags)
    ));
}

#[cfg(feature = "std")]
#[test]
fn codec_options_parallel_tuning_overrides_policy_without_env() {
    let custom = galois_8::ReedSolomon::with_options(
        10,
        4,
        CodecOptions::builder()
            .min_parallel_shard_bytes(32 * 1024)
            .min_bytes_per_job(16 * 1024)
            .max_parallel_jobs(3)
            .build(),
    )
    .unwrap();
    let policy = custom.effective_parallel_policy();
    assert_eq!(policy.min_parallel_shard_bytes, 32 * 1024);
    assert_eq!(policy.min_bytes_per_job, 16 * 1024);
    assert_eq!(policy.max_jobs, 3);

    // Small expected shard size (< 64 KiB) forces serial execution.
    let small_auto = galois_8::ReedSolomon::with_options(
        10,
        4,
        CodecOptions::builder()
            .auto_parallel_for_shard_size(16 * 1024)
            .build(),
    )
    .unwrap();
    assert_eq!(small_auto.effective_parallel_policy().max_jobs, 1);

    // 256 KiB expected shard size selects 4 jobs.
    let large_auto = galois_8::ReedSolomon::with_options(
        10,
        4,
        CodecOptions::builder()
            .auto_parallel_for_shard_size(256 * 1024)
            .build(),
    )
    .unwrap();
    assert_eq!(large_auto.effective_parallel_policy().max_jobs, 4);
}

#[cfg(feature = "std")]
#[test]
fn leopard_gf8_parallel_multichunk_decode_matches_serial_and_pruning() {
    // 320 KiB = 5 * 64 KiB chunks (>= PARALLEL_MIN_SHARD_BYTES) => exercises Leopard GF8 parallel chunk decode.
    let shard_size = 320 * 1024;
    let data_shards = 16;
    let parity_shards = 8;
    let total = data_shards + parity_shards;

    let rs_par = galois_8::ReedSolomon::with_options(
        data_shards,
        parity_shards,
        CodecOptions::builder()
            .codec_family(CodecFamily::LeopardGF8)
            .max_parallel_jobs(4)
            .build(),
    )
    .unwrap();
    let rs_ser = galois_8::ReedSolomon::with_options(
        data_shards,
        parity_shards,
        CodecOptions::builder()
            .codec_family(CodecFamily::LeopardGF8)
            .max_parallel_jobs(1)
            .build(),
    )
    .unwrap();

    let mut shards: Vec<Vec<u8>> = (0..data_shards)
        .map(|i| pattern_bytes(shard_size, i + 5))
        .collect();
    shards.extend((0..parity_shards).map(|_| vec![0u8; shard_size]));
    rs_par.encode(&mut shards).unwrap();
    let original = shards.clone();

    let erasures = [0usize, 5, 15, 16, 23];
    let mut damaged_par: Vec<Option<Vec<u8>>> = original.iter().cloned().map(Some).collect();
    for &idx in &erasures {
        damaged_par[idx] = None;
    }
    let mut damaged_ser = damaged_par.clone();

    // Full parallel vs serial recovery.
    rs_par.reconstruct_opt(&mut damaged_par).unwrap();
    rs_ser.reconstruct_opt(&mut damaged_ser).unwrap();
    assert_eq!(damaged_par, damaged_ser);
    for (idx, shard) in damaged_par.iter().enumerate() {
        assert_eq!(shard.as_deref(), Some(original[idx].as_slice()));
    }

    // Sparse single-target parallel recovery (exercises FFT pruning + Rayon).
    let mut sparse: Vec<Option<Vec<u8>>> = original.iter().cloned().map(Some).collect();
    for &idx in &erasures {
        sparse[idx] = None;
    }
    let mut required = vec![false; total];
    required[15] = true;
    rs_par.reconstruct_some_opt(&mut sparse, &required).unwrap();
    assert_eq!(sparse[15].as_deref(), Some(original[15].as_slice()));
    assert!(sparse[0].is_none());
    assert!(sparse[23].is_none());
}

#[cfg(feature = "std")]
#[test]
fn stream_codec_facade_roundtrips_and_rejects_leopard() {
    use rustfs_erasure_codec::stream::StreamCodec;

    // Leopard codecs are rejected up front.
    let err = StreamCodec::with_options(
        4,
        2,
        CodecOptions::builder()
            .codec_family(CodecFamily::LeopardGF8)
            .build(),
        StreamOptions::default(),
    )
    .unwrap_err();
    assert_eq!(err, Error::UnsupportedCodecFamily);

    let mut sc = StreamCodec::with_options(
        4,
        2,
        CodecOptions::default(),
        StreamOptions::new().with_block_size(2048),
    )
    .unwrap()
    .with_read_io_mode(StreamIoMode::Parallel)
    .with_write_io_mode(StreamIoMode::Serial)
    .with_strict_validation(true);
    assert_eq!(sc.data_shard_count(), 4);
    assert_eq!(sc.parity_shard_count(), 2);
    assert_eq!(sc.total_shard_count(), 6);

    let payload = pattern_bytes(11_111, 9);
    let mut data_shards = vec![Vec::new(); 4];
    sc.split(
        &mut Cursor::new(payload.as_slice()),
        &mut data_shards,
        payload.len() as u64,
    )
    .unwrap();

    let mut data_readers: Vec<&[u8]> = data_shards.iter().map(Vec::as_slice).collect();
    let mut parity_shards = vec![Vec::new(); 2];
    sc.encode(&mut data_readers, &mut parity_shards).unwrap();

    let mut all_readers: Vec<&[u8]> = data_shards
        .iter()
        .chain(parity_shards.iter())
        .map(Vec::as_slice)
        .collect();
    assert!(sc.verify(&mut all_readers).unwrap());

    // Data-only recovery.
    let mut readers: Vec<Option<&[u8]>> = vec![
        None,
        Some(data_shards[1].as_slice()),
        Some(data_shards[2].as_slice()),
        Some(data_shards[3].as_slice()),
        None,
        Some(parity_shards[1].as_slice()),
    ];
    let mut writers: Vec<Option<Vec<u8>>> = vec![Some(Vec::new()), None, None, None];
    sc.reconstruct_data(&mut readers, &mut writers).unwrap();
    assert_eq!(writers[0].as_deref(), Some(data_shards[0].as_slice()));

    // Join back and clear workspace.
    let mut join_in: Vec<&[u8]> = vec![
        writers[0].as_deref().unwrap(),
        data_shards[1].as_slice(),
        data_shards[2].as_slice(),
        data_shards[3].as_slice(),
    ];
    let mut rebuilt = Vec::new();
    sc.join(&mut rebuilt, &mut join_in, payload.len() as u64)
        .unwrap();
    assert_eq!(rebuilt, payload);
    sc.clear_workspace();
}

#[test]
fn published_matrix_modes_remain_exhaustive() {
    fn mode_id(mode: MatrixMode) -> u8 {
        match mode {
            MatrixMode::Vandermonde => 0,
            MatrixMode::Cauchy => 1,
            MatrixMode::JerasureLike => 2,
            MatrixMode::Custom => 3,
        }
    }
    assert_eq!(mode_id(MatrixMode::Custom), 3);
}

#[cfg(feature = "std")]
#[test]
fn strict_stream_validation_preserves_completed_blocks_and_can_be_reused() {
    use rustfs_erasure_codec::stream::StreamCodec;
    for mode in [StreamIoMode::Serial, StreamIoMode::Parallel] {
        let mut stream = StreamCodec::with_options(
            2,
            1,
            CodecOptions::default(),
            StreamOptions::new().with_block_size(1024),
        )
        .unwrap()
        .with_read_io_mode(mode)
        .with_write_io_mode(mode)
        .with_strict_validation(true);
        let mut parity = [Vec::new()];
        let err = stream
            .encode(&mut [b"abcd".as_slice(), b"xy".as_slice()], &mut parity)
            .unwrap_err();
        assert_eq!(err.shard_index, 1);
        assert!(matches!(
            err.kind,
            StreamErrorKind::Codec(Error::IncorrectShardSize)
        ));
        assert!(parity[0].is_empty());

        let mut empty = [b"".as_slice(); 3];
        let err = stream.encode(&mut empty[..2], &mut parity).unwrap_err();
        assert!(matches!(
            err.kind,
            StreamErrorKind::Codec(Error::EmptyShard)
        ));
        let err = stream.verify(&mut empty).unwrap_err();
        assert!(matches!(
            err.kind,
            StreamErrorKind::Codec(Error::EmptyShard)
        ));

        let a = pattern_bytes(1025, 1);
        let b = pattern_bytes(1025, 2);
        let mut expected = [vec![0; 1024]];
        stream
            .codec()
            .encode_sep(&[&a[..1024], &b[..1024]], &mut expected)
            .unwrap();
        let err = stream
            .encode(&mut [a.as_slice(), &b[..1024]], &mut parity)
            .unwrap_err();
        assert_eq!(err.shard_index, 1);
        assert!(matches!(
            err.kind,
            StreamErrorKind::Codec(Error::IncorrectShardSize)
        ));
        assert_eq!(parity, expected);
        parity[0].clear();
        stream
            .encode(&mut [a.as_slice(), b.as_slice()], &mut parity)
            .unwrap();
        assert!(
            stream
                .verify(&mut [a.as_slice(), b.as_slice(), parity[0].as_slice()])
                .unwrap()
        );
        let err = stream
            .verify(&mut [a.as_slice(), b.as_slice(), &parity[0][..1024]])
            .unwrap_err();
        assert_eq!(err.shard_index, 2);
        assert!(matches!(
            err.kind,
            StreamErrorKind::Codec(Error::IncorrectShardSize)
        ));

        let mut padded = [Vec::new()];
        let mut permissive = stream.with_strict_validation(false);
        permissive
            .encode(&mut [b"abcd".as_slice(), b"xy".as_slice()], &mut padded)
            .unwrap();
        assert_eq!(padded[0].len(), 4);
        assert!(permissive.verify(&mut [b"".as_slice(); 3]).unwrap());
    }
}

#[test]
fn leopard_parity_only_recovery_preserves_present_and_unrequested_shards() {
    for (family, data, parity, chunk_bytes) in [
        (CodecFamily::LeopardGF8, 16, 5, 32 * 1024),
        (CodecFamily::LeopardGF16, 32, 7, 64 * 1024),
        (CodecFamily::LeopardGF16, 254, 3, 64 * 1024),
    ] {
        let codec = galois_8::ReedSolomon::with_options(
            data,
            parity,
            CodecOptions::builder()
                .codec_family(family)
                .max_parallel_jobs(1)
                .build(),
        )
        .unwrap();
        let mut lengths = vec![64, chunk_bytes, chunk_bytes + 64];
        if data > 64 {
            lengths.truncate(1);
        }
        for len in lengths {
            let mut shards: Vec<_> = (0..data + parity)
                .map(|index| pattern_bytes(len, index))
                .collect();
            codec.encode(&mut shards).unwrap();
            let mut recovered: Vec<_> = shards.iter().cloned().map(Some).collect();
            let target = data + parity - 1;
            recovered[data] = None;
            recovered[target] = None;
            let mut required = vec![false; data + parity];
            required[target] = true;
            codec.reconstruct_some(&mut recovered, &required).unwrap();
            assert_eq!(recovered[target].as_ref(), Some(&shards[target]));
            assert!(recovered[data].is_none());
            for (index, shard) in recovered.iter().enumerate() {
                if index != data {
                    assert_eq!(shard.as_ref(), Some(&shards[index]));
                }
            }
            codec.reconstruct(&mut recovered).unwrap();
            assert!(
                recovered
                    .iter()
                    .zip(shards.iter())
                    .all(|(actual, expected)| actual.as_ref() == Some(expected))
            );
        }
    }
}

#[cfg(feature = "std")]
#[test]
fn leopard_multichunk_parity_recovery_respects_selected_indices_and_short_tail() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    for family in [CodecFamily::LeopardGF8, CodecFamily::LeopardGF16] {
        let (data, parity, len) = (16, 7, 5 * 64 * 1024 + 64);
        let codec = galois_8::ReedSolomon::with_options(
            data,
            parity,
            CodecOptions::builder()
                .codec_family(family)
                .max_parallel_jobs(4)
                .min_parallel_shard_bytes(1)
                .min_bytes_per_job(128 * 1024)
                .build(),
        )
        .unwrap();
        let mut shards: Vec<_> = (0..data + parity)
            .map(|index| pattern_bytes(len, index))
            .collect();
        codec.encode(&mut shards).unwrap();
        let mut actual: Vec<_> = shards.iter().cloned().map(Some).collect();
        let selected = [data, data + parity - 1];
        let skipped = data + 2;
        let mut required = vec![false; data + parity];
        for index in selected {
            actual[index] = None;
            required[index] = true;
        }
        actual[skipped] = None;
        pool.install(|| codec.reconstruct_some_opt(&mut actual, &required))
            .unwrap();
        for (index, shard) in actual.iter().enumerate() {
            if index == skipped {
                assert!(shard.is_none());
            } else {
                assert_eq!(shard.as_ref(), Some(&shards[index]));
            }
        }
        pool.install(|| codec.reconstruct_opt(&mut actual)).unwrap();
        assert!(
            actual
                .iter()
                .zip(shards.iter())
                .all(|(actual, expected)| actual.as_ref() == Some(expected))
        );
    }
}

#[cfg(target_endian = "little")]
#[test]
fn leopard_gf16_wide_sparse_locator_recovers_mixed_erasures() {
    for (data, parity) in [(508, 3), (1020, 4)] {
        let codec = galois_8::ReedSolomon::with_options(
            data,
            parity,
            CodecOptions::builder()
                .codec_family(CodecFamily::LeopardGF16)
                .max_parallel_jobs(1)
                .build(),
        )
        .unwrap();
        let mut shards: Vec<_> = (0..data + parity)
            .map(|index| pattern_bytes(64, index))
            .collect();
        codec.encode(&mut shards).unwrap();
        // Exercise different missing data offsets and alternate which shard is
        // requested. Keep the other missing position in the locator input.
        for (data_lost, parity_lost, require_data) in
            [(0, data, true), (data - 1, data + parity - 1, false)]
        {
            let mut damaged: Vec<_> = shards.iter().cloned().map(Some).collect();
            damaged[data_lost] = None;
            damaged[parity_lost] = None;
            let (target, skipped) = if require_data {
                (data_lost, parity_lost)
            } else {
                (parity_lost, data_lost)
            };
            let mut required = vec![false; data + parity];
            required[target] = true;
            codec.reconstruct_some(&mut damaged, &required).unwrap();
            assert!(damaged[skipped].is_none());
            for (index, shard) in damaged.iter().enumerate() {
                if index != skipped {
                    assert_eq!(shard.as_ref(), Some(&shards[index]));
                }
            }
        }
    }
}

#[cfg(target_endian = "little")]
#[test]
fn leopard_gf16_transforms_recover_dense_and_wide_mixed_erasures() {
    for (data, parity, lost_data) in [(480, 32, 16), (4093, 4, 1), (8190, 4, 1)] {
        let codec = galois_8::ReedSolomon::with_options(
            data,
            parity,
            CodecOptions::builder()
                .codec_family(CodecFamily::LeopardGF16)
                .max_parallel_jobs(1)
                .build(),
        )
        .unwrap();
        let mut shards: Vec<_> = (0..data + parity)
            .map(|index| pattern_bytes(64, index))
            .collect();
        codec.encode(&mut shards).unwrap();
        let mut damaged: Vec<_> = shards.iter().cloned().map(Some).collect();
        for i in 0..lost_data {
            damaged[i * 19] = None;
        }
        let missing_parity = data + parity - 1;
        damaged[missing_parity] = None;
        let mut required = vec![false; data + parity];
        required[missing_parity] = true;
        codec.reconstruct_some(&mut damaged, &required).unwrap();
        assert_eq!(
            damaged[missing_parity].as_ref(),
            Some(&shards[missing_parity])
        );
        assert!(damaged[0].is_none());
        codec.reconstruct(&mut damaged).unwrap();
        assert!(
            damaged
                .iter()
                .zip(&shards)
                .all(|(actual, expected)| actual.as_ref() == Some(expected))
        );
    }
}

#[cfg(target_endian = "little")]
#[test]
fn leopard_gf16_sparse_outputs_recover_distant_lanes_in_wide_layouts() {
    // 4089+8 ends its active FFT range on the first lane of a radix-2 pair.
    for (data, parity) in [(1016, 8), (4089, 8), (4090, 8), (16_382, 4), (16_378, 8)] {
        let codec = galois_8::ReedSolomon::with_options(
            data,
            parity,
            CodecOptions::builder()
                .codec_family(CodecFamily::LeopardGF16)
                .max_parallel_jobs(1)
                .build(),
        )
        .unwrap();
        let mut shards: Vec<_> = (0..data + parity)
            .map(|index| pattern_bytes(64, index))
            .collect();
        codec.encode(&mut shards).unwrap();
        for (targets, missing_data) in [
            (&[data - 1][..], [0, data - 1]),
            (&[0, data + parity - 1][..], [0, data - 1]),
            (&[data - 1, 0][..], [0, data - 1]),
            (&[0, 1][..], [0, 1]),
        ] {
            let erasures = [missing_data[0], missing_data[1], data + parity - 1];
            let mut damaged: Vec<_> = shards.iter().cloned().map(Some).collect();
            for index in erasures {
                damaged[index] = None;
            }
            let mut required = vec![false; data + parity];
            for &index in targets {
                required[index] = true;
            }
            codec.reconstruct_some(&mut damaged, &required).unwrap();
            for (index, shard) in damaged.iter().enumerate() {
                if erasures.contains(&index) && !required[index] {
                    assert!(shard.is_none());
                } else {
                    assert_eq!(shard.as_ref(), Some(&shards[index]));
                }
            }
        }
    }
}
