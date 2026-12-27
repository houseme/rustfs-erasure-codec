#![cfg(feature = "std")]

use rustfs_erasure_codec::{CodecFamily, CodecOptions, Error, Field, ReedSolomon, galois_8};

fn data_shards(count: usize, len: usize) -> Vec<Vec<u8>> {
    (0..count)
        .map(|row| {
            (0..len)
                .map(|offset| (row * 41 + offset * 13) as u8)
                .collect()
        })
        .collect()
}

#[test]
fn in_place_encoding_checks_the_output_layout_once_before_writing() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Shard {
        bytes: Vec<u8>,
        reads: AtomicUsize,
    }

    impl AsRef<[u8]> for Shard {
        fn as_ref(&self) -> &[u8] {
            self.reads.fetch_add(1, Ordering::Relaxed);
            &self.bytes
        }
    }

    impl AsMut<[u8]> for Shard {
        fn as_mut(&mut self) -> &mut [u8] {
            &mut self.bytes
        }
    }

    let codec = galois_8::ReedSolomon::new(4, 2).unwrap();
    let data = data_shards(4, 65);
    let mut expected = vec![vec![0; 65]; 2];
    codec.encode_sep(&data, &mut expected).unwrap();
    for entry in 0..3 {
        let mut shards: Vec<_> = data
            .iter()
            .cloned()
            .chain(vec![vec![0xa5; 65]; 2])
            .map(|bytes| Shard {
                bytes,
                reads: AtomicUsize::new(0),
            })
            .collect();
        match entry {
            0 => codec.encode(&mut shards),
            1 => codec.encode_par(&mut shards),
            _ => codec.encode_opt(&mut shards),
        }
        .unwrap();
        for (output, reference) in shards[4..].iter().zip(&expected) {
            assert_eq!(output.reads.load(Ordering::Relaxed), 1, "entry {entry}");
            assert_eq!(&output.bytes, reference);
        }
    }
}

#[test]
fn in_place_length_checks_reject_each_bad_shard_before_writing() {
    for data_count in [3, 4, 5] {
        let codec = galois_8::ReedSolomon::new(data_count, 2).unwrap();
        for len in [32, 63, 65, 96, 511, 512] {
            for bad in 0..data_count + 2 {
                let mut shards = data_shards(data_count + 2, len);
                shards[bad].pop();
                let before = shards.clone();
                assert_eq!(codec.encode(&mut shards), Err(Error::IncorrectShardSize));
                assert_eq!(shards, before, "data={data_count} len={len} bad={bad}");
            }
        }
    }
}

// Each failure is a safe Field implementation. Classic must finish preparation
// before any kernel write, then use ordinary field arithmetic on the original
// elements when a native view is missing or inconsistent.
struct InconsistentViews<const MODE: u8>;

impl<const MODE: u8> Field for InconsistentViews<MODE> {
    const ORDER: usize = 256;
    type Elem = u8;
    fn add(a: u8, b: u8) -> u8 {
        galois_8::add(a, b)
    }
    fn mul(a: u8, b: u8) -> u8 {
        galois_8::mul(a, b)
    }
    fn div(a: u8, b: u8) -> u8 {
        galois_8::div(a, b)
    }
    fn exp(a: u8, n: usize) -> u8 {
        galois_8::exp(a, n)
    }
    fn zero() -> u8 {
        0
    }
    fn one() -> u8 {
        1
    }
    fn nth_internal(n: usize) -> u8 {
        n as u8
    }

    fn as_gf8_slice(slice: &[u8]) -> Option<&[u8]> {
        match MODE {
            1 if slice.len() > 16 => Some(&slice[..slice.len() - 1]),
            2 if matches!(slice.len(), 4 | 10) => None,
            4 if slice.len() == 65 => Some(&[0; 66]),
            5 if slice.len() > 16 => None,
            _ => Some(slice),
        }
    }

    fn as_gf8_slice_mut(slice: &mut [u8]) -> Option<&mut [u8]> {
        if MODE == 3 && !slice.is_empty() {
            let len = slice.len();
            Some(&mut slice[..len - 1])
        } else {
            Some(slice)
        }
    }

    fn mul_slice(elem: u8, input: &[u8], out: &mut [u8]) {
        assert!(
            out.iter().all(|&byte| byte == 0xa5),
            "fallback started after an output was modified"
        );
        galois_8::Field::mul_slice(elem, input, out);
    }
    fn mul_slice_add(elem: u8, input: &[u8], out: &mut [u8]) {
        galois_8::Field::mul_slice_add(elem, input, out);
    }
}

fn check_native_view_fallback<const MODE: u8>(len: usize, k: usize, p: usize) {
    let options = CodecOptions::builder().max_parallel_jobs(2).build();
    let codec = ReedSolomon::<InconsistentViews<MODE>>::with_options(k, p, options).unwrap();
    let reference = galois_8::ReedSolomon::new(k, p).unwrap();
    let data = data_shards(k, len);
    let mut expected = vec![vec![0; len]; p];
    reference.encode_sep(&data, &mut expected).unwrap();
    for parallel_entry in [false, true] {
        let mut actual = vec![vec![0xa5; len]; p];
        if parallel_entry {
            codec.encode_sep_par(&data, &mut actual).unwrap();
        } else {
            codec.encode_sep(&data, &mut actual).unwrap();
        }
        assert_eq!(actual, expected);
    }
    let mut shards = data;
    shards.extend(expected.clone());
    for corrupt in [false, true] {
        if corrupt {
            shards[k + p - 1][len - 1] ^= 0x5a;
        }
        let mut scratch = vec![vec![0xa5; len]; p];
        assert_eq!(
            codec.verify_with_buffer(&shards, &mut scratch).unwrap(),
            !corrupt
        );
        assert_eq!(scratch, expected);
    }
}

#[test]
fn recovery_rejects_inconsistent_native_views_before_writing_a_vector() {
    fn check<const MODE: u8>(len: usize) {
        let codec = ReedSolomon::<InconsistentViews<MODE>>::new(10, 4).unwrap();
        let mut shards = data_shards(14, len);
        galois_8::ReedSolomon::new(10, 4)
            .unwrap()
            .encode(&mut shards)
            .unwrap();
        let mut slots: Vec<_> = shards.iter().cloned().map(|s| (s, true)).collect();
        for i in [0, 9] {
            slots[i] = (vec![0xa5; len], false);
        }
        codec.reconstruct_data(&mut slots).unwrap();
        for ((actual, present), expected) in slots.iter().zip(&shards) {
            assert!(*present);
            assert_eq!(actual, expected);
        }
    }
    for len in [64, 65, 128, 255, 256] {
        check::<1>(len);
        check::<2>(len);
        check::<3>(len);
        check::<5>(len);
    }
    check::<4>(65);
}

#[test]
fn short_dual_recovery_preserves_bytes_and_publication_order() {
    let codec = galois_8::ReedSolomon::new(10, 4).unwrap();
    for len in [63, 64, 65] {
        let mut expected = data_shards(10, len);
        let mut parity = vec![vec![0; len]; 4];
        for (i, shard) in expected.iter().enumerate() {
            codec.encode_single_sep(i, shard, &mut parity).unwrap();
        }
        expected.extend(parity);
        for first in 0..10 {
            for second in first + 1..10 {
                let mut slots: Vec<_> = expected.iter().cloned().map(|s| (s, true)).collect();
                slots[first] = (vec![0xa5; len], false);
                slots[second] = (vec![0x5a; len - 1], false);
                assert_eq!(
                    codec.reconstruct_data(&mut slots),
                    Err(Error::IncorrectShardSize)
                );
                assert!(slots[first].1);
                assert_eq!(slots[first].0, expected[first]);
                assert!(!slots[second].1);
                assert_eq!(slots[second].0, vec![0x5a; len - 1]);

                // Repeat with the same erasure pattern and a valid second slot.
                slots[first].0.fill(0xa5);
                slots[first].1 = false;
                slots[second].0.push(0x5a);
                codec.reconstruct_data(&mut slots).unwrap();
                for ((bytes, present), original) in slots.iter().zip(&expected) {
                    assert!(*present);
                    assert_eq!(bytes, original, "len={len}, losses={first},{second}");
                }
            }
        }
    }
}

#[test]
fn failed_native_preparation_falls_back_before_any_parity_write() {
    for (k, p, len) in [
        (10, 4, 64),
        (10, 4, 65),
        (10, 4, 1024 * 1024 + 1),
        (8, 3, 224),
        (8, 3, 225),
        (8, 3, 255),
        (8, 3, 256),
        (8, 3, 257),
        (4, 2, 128),
        (4, 2, 192),
        (4, 2, 257),
        (4, 2, 512),
    ] {
        check_native_view_fallback::<1>(len, k, p);
        check_native_view_fallback::<2>(len, k, p);
        check_native_view_fallback::<3>(len, k, p);
        check_native_view_fallback::<5>(len, k, p);
    }
    check_native_view_fallback::<4>(65, 10, 4);
    check_native_view_fallback::<4>(65, 4, 2);
}

#[test]
fn leopard_uses_the_same_checked_views_without_writing_on_error() {
    for codec_family in [CodecFamily::LeopardGF8, CodecFamily::LeopardGF16] {
        if codec_family == CodecFamily::LeopardGF16 && cfg!(target_endian = "big") {
            continue;
        }
        let codec = ReedSolomon::<InconsistentViews<3>>::with_options(
            10,
            4,
            CodecOptions::builder().codec_family(codec_family).build(),
        )
        .unwrap();
        let data = data_shards(10, 64);
        let mut parity = vec![vec![0xa5; 64]; 4];
        assert_eq!(
            codec.encode_sep(&data, &mut parity),
            Err(Error::IncorrectShardSize)
        );
        assert!(parity.iter().flatten().all(|&byte| byte == 0xa5));
        assert_eq!(
            codec.encode_sep_par(&data, &mut parity),
            Err(Error::IncorrectShardSize)
        );
        assert!(parity.iter().flatten().all(|&byte| byte == 0xa5));
    }
}

#[cfg(feature = "benchmark-metrics")]
#[test]
fn adaptive_encoding_entries_record_one_policy_decision() {
    let codec = galois_8::ReedSolomon::with_options(
        4,
        4,
        CodecOptions::builder().max_parallel_jobs(2).build(),
    )
    .unwrap();
    let data = data_shards(4, 512 * 1024 + 1);
    let mut parity = vec![vec![0; data[0].len()]; 4];
    codec.reset_runtime_profile_stats();
    codec.encode_sep_par(&data, &mut parity).unwrap();
    assert_eq!(codec.runtime_profile_stats().parallel_policy_calls, 1);

    codec.reset_runtime_profile_stats();
    codec
        .encode_single_sep_opt(0, &data[0], &mut parity)
        .unwrap();
    assert_eq!(codec.runtime_profile_stats().parallel_policy_calls, 1);
    let expected = parity.clone();
    let mut shards = data.clone();
    shards.extend(vec![vec![0; data[0].len()]; 4]);
    codec.reset_runtime_profile_stats();
    codec.encode_single_opt(0, &mut shards).unwrap();
    assert_eq!(codec.runtime_profile_stats().parallel_policy_calls, 1);
    assert_eq!(&shards[4..], &expected);
}

#[cfg(feature = "benchmark-metrics")]
#[test]
fn adaptive_verification_entries_record_one_policy_decision() {
    let codec = galois_8::ReedSolomon::with_options(
        4,
        4,
        CodecOptions::builder().max_parallel_jobs(2).build(),
    )
    .unwrap();
    let mut shards = data_shards(8, 512 * 1024 + 1);
    codec.encode(&mut shards).unwrap();
    let mut buffer = vec![vec![0; shards[0].len()]; 4];
    let mut workspace = rustfs_erasure_codec::VerifyWorkspace::new(&codec, shards[0].len());

    codec.reset_runtime_profile_stats();
    assert!(codec.verify_opt(&shards).unwrap());
    assert_eq!(codec.runtime_profile_stats().parallel_policy_calls, 1);

    codec.reset_runtime_profile_stats();
    assert!(codec.verify_with_buffer_opt(&shards, &mut buffer).unwrap());
    assert_eq!(codec.runtime_profile_stats().parallel_policy_calls, 1);

    codec.reset_runtime_profile_stats();
    assert!(
        codec
            .verify_with_workspace_opt(&shards, &mut workspace)
            .unwrap()
    );
    assert_eq!(codec.runtime_profile_stats().parallel_policy_calls, 1);
}

#[test]
fn serial_optimized_verification_preserves_parity_and_detects_corruption() {
    for (data, parity) in [(4, 2), (6, 3), (8, 3), (8, 4), (10, 4), (12, 4)] {
        for len in [65, 65_536] {
            let codec = galois_8::ReedSolomon::with_options(
                data,
                parity,
                CodecOptions::builder().max_parallel_jobs(1).build(),
            )
            .unwrap();
            let mut shards = data_shards(data + parity, len);
            codec.encode(&mut shards).unwrap();
            let expected = shards[data..].to_vec();
            let mut buffer = vec![vec![0xa5; len]; parity];
            let mut workspace = rustfs_erasure_codec::VerifyWorkspace::new(&codec, 1);

            for corrupt in [false, true] {
                if corrupt {
                    shards[data + parity - 1][len - 1] ^= 0x73;
                }
                let reference = codec.verify(&shards).unwrap();
                assert_eq!(reference, !corrupt);
                assert_eq!(codec.verify_opt(&shards).unwrap(), reference);
                assert_eq!(
                    codec.verify_with_buffer_opt(&shards, &mut buffer).unwrap(),
                    reference
                );
                assert_eq!(buffer, expected);
                assert_eq!(
                    codec
                        .verify_with_workspace_opt(&shards, &mut workspace)
                        .unwrap(),
                    reference
                );
                assert_eq!(workspace.shard_len(), Some(len));
            }
        }
    }
}

#[cfg(any(rse_aarch64_neon, rse_x86_avx2))]
mod native {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static VIEW_CALLS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    }

    struct CountedViews;
    impl Field for CountedViews {
        const ORDER: usize = 256;
        type Elem = u8;
        fn add(a: u8, b: u8) -> u8 {
            galois_8::add(a, b)
        }
        fn mul(a: u8, b: u8) -> u8 {
            galois_8::mul(a, b)
        }
        fn div(a: u8, b: u8) -> u8 {
            galois_8::div(a, b)
        }
        fn exp(a: u8, n: usize) -> u8 {
            galois_8::exp(a, n)
        }
        fn zero() -> u8 {
            0
        }
        fn one() -> u8 {
            1
        }
        fn nth_internal(n: usize) -> u8 {
            n as u8
        }
        fn as_gf8_slice(slice: &[u8]) -> Option<&[u8]> {
            VIEW_CALLS.with(|calls| {
                let (read, write) = calls.get();
                calls.set((read + 1, write));
            });
            Some(slice)
        }
        fn as_gf8_slice_mut(slice: &mut [u8]) -> Option<&mut [u8]> {
            VIEW_CALLS.with(|calls| {
                let (read, write) = calls.get();
                calls.set((read, write + 1));
            });
            Some(slice)
        }
    }

    fn expected_native_view_calls(len: usize) -> (usize, usize) {
        match galois_8::active_backend_id() {
            galois_8::BackendId::RustGfniAvx2 if len < 32 => (1, 1),
            _ => (15, 5),
        }
    }

    #[cfg(rse_x86_gfni)]
    #[test]
    fn single_output_gfni_entries_keep_coefficient_streaming() {
        if !std::is_x86_feature_detected!("gfni") || !std::is_x86_feature_detected!("avx2") {
            return;
        }
        const CHILD: &str = "RSE_SINGLE_OUTPUT_STREAMING_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "native::single_output_gfni_entries_keep_coefficient_streaming",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(CHILD, "1")
                .env("RSE_BACKEND_OVERRIDE", "auto")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        assert!(matches!(
            galois_8::active_backend_id(),
            galois_8::BackendId::RustGfniAvx2 | galois_8::BackendId::RustGfniAvx512
        ));
        for len in [1024, 4096] {
            for data_count in [4, 10, 32] {
                let data = data_shards(data_count, len);
                let one = ReedSolomon::<CountedViews>::new(data_count, 1).unwrap();
                let mut parity = vec![vec![0; len]];
                VIEW_CALLS.with(|calls| calls.set((0, 0)));
                one.encode_sep(&data, &mut parity).unwrap();
                assert_eq!(VIEW_CALLS.with(Cell::get), (1, 1));
                let mut expected = vec![vec![0; len]];
                galois_8::ReedSolomon::new(data_count, 1)
                    .unwrap()
                    .encode_sep(&data, &mut expected)
                    .unwrap();
                assert_eq!(parity, expected);

                let codec = ReedSolomon::<CountedViews>::new(data_count, 4).unwrap();
                let mut original = data;
                original.extend(vec![vec![0; len]; 4]);
                galois_8::ReedSolomon::new(data_count, 4)
                    .unwrap()
                    .encode(&mut original)
                    .unwrap();
                let mut slots: Vec<_> = original.iter().cloned().map(Some).collect();
                slots[0] = None;
                VIEW_CALLS.with(|calls| calls.set((0, 0)));
                codec.reconstruct(&mut slots).unwrap();
                assert_eq!(VIEW_CALLS.with(Cell::get), (0, 0));
                assert!(
                    slots
                        .iter()
                        .zip(&original)
                        .all(|(a, b)| a.as_ref() == Some(b))
                );
            }
        }
        eprintln!("GFNI single-output encoding and reconstruction retained coefficient streaming");
    }

    #[test]
    fn serial_verification_uses_the_checked_native_encoder() {
        #[cfg(rse_x86_avx2)]
        if !std::is_x86_feature_detected!("avx2") {
            return;
        }
        const CHILD: &str = "RSE_VERIFICATION_PREPARATION_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "native::serial_verification_uses_the_checked_native_encoder",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(CHILD, "1")
                .env("RSE_BACKEND_OVERRIDE", "auto")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let codec = ReedSolomon::<CountedViews>::new(10, 4).unwrap();
        let reference = galois_8::ReedSolomon::new(10, 4).unwrap();
        // Check both the AVX2 minimum and the end of the masked AVX-512 path.
        // Eligible native rows prepare every complete view exactly once.
        for len in [31, 32, 33, 63, 64, 65, 127, 128, 255, 256, 16 * 1024] {
            let expected_calls = expected_native_view_calls(len);
            let mut shards = data_shards(10, len);
            shards.extend(vec![vec![0; len]; 4]);
            reference.encode(&mut shards).unwrap();
            let mut scratch = vec![vec![0xa5; len]; 4];
            let mut workspace = rustfs_erasure_codec::VerifyWorkspace::new(&codec, len);
            for corrupt in [false, true] {
                if corrupt {
                    shards[13][len - 1] ^= 0x5a;
                }
                for entry in 0..3 {
                    VIEW_CALLS.with(|calls| calls.set((0, 0)));
                    let valid = match entry {
                        0 => codec.verify(&shards),
                        1 => codec.verify_with_buffer(&shards, &mut scratch),
                        _ => codec.verify_with_workspace(&shards, &mut workspace),
                    }
                    .unwrap();
                    assert_eq!(valid, !corrupt, "entry={entry}, len={len}");
                    assert_eq!(VIEW_CALLS.with(Cell::get), expected_calls, "entry={entry}");
                }
            }
        }
    }

    #[test]
    fn native_views_are_prepared_once_for_serial_and_parallel_entries() {
        #[cfg(rse_x86_avx2)]
        if !std::is_x86_feature_detected!("avx2") {
            return;
        }
        const CHILD: &str = "RSE_ENCODING_PREPARATION_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "native::native_views_are_prepared_once_for_serial_and_parallel_entries",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .env("RSE_BACKEND_OVERRIDE", "auto")
                .env("RS_PARALLEL_POLICY_MIN_PARALLEL_SHARD_BYTES", "1")
                .env("RS_PARALLEL_POLICY_MIN_BYTES_PER_JOB", "65536")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let codec = ReedSolomon::<CountedViews>::with_options(
            10,
            4,
            CodecOptions::builder().max_parallel_jobs(2).build(),
        )
        .unwrap();
        for parallel_entry in [false, true] {
            // x86 keeps the existing generic parallel route. The serial-fallback
            // decision still exercises the same single preparation on that arch.
            let len = if cfg!(rse_x86_avx2) && parallel_entry {
                65
            } else {
                1024 * 1024 + 1
            };
            let entry_codec = if cfg!(rse_x86_avx2) && parallel_entry {
                ReedSolomon::<CountedViews>::with_options(
                    10,
                    4,
                    CodecOptions::builder().max_parallel_jobs(1).build(),
                )
                .unwrap()
            } else {
                codec.clone()
            };
            let data = data_shards(10, len);
            let mut parity = vec![vec![0; len]; 4];
            VIEW_CALLS.with(|calls| calls.set((0, 0)));
            if parallel_entry {
                entry_codec.encode_sep_par(&data, &mut parity).unwrap();
            } else {
                entry_codec.encode_sep(&data, &mut parity).unwrap();
            }
            // The small GFNI fallback has only the empty capability probes;
            // eligible native rows prepare all complete views once.
            let expected_calls = expected_native_view_calls(len);
            assert_eq!(VIEW_CALLS.with(Cell::get), expected_calls);
            let mut expected = vec![vec![0; len]; 4];
            galois_8::ReedSolomon::new(10, 4)
                .unwrap()
                .encode_sep(&data, &mut expected)
                .unwrap();
            assert_eq!(parity, expected);
        }
    }
}
