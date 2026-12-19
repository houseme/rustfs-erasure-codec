#![cfg(feature = "std")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use rustfs_erasure_codec::{
    CodecFamily, CodecOptions, Error, Field, MatrixMode, ReedSolomon, VerifyWorkspace,
};

thread_local! {
    static REQUESTS: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
}

struct CountingAllocator;

fn record(bytes: usize) {
    let _ = REQUESTS.try_with(|state| {
        if let Some((calls, total)) = state.get() {
            state.set(Some((calls + 1, total + bytes)));
        }
    });
}

// SAFETY: requests are forwarded unchanged to System. Integer bookkeeping is
// thread-local, does not allocate, and never reads or writes allocation memory.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record(layout.size());
        // SAFETY: the caller supplies a valid GlobalAlloc layout.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record(layout.size());
        // SAFETY: System preserves the caller's zero-initialization request.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        record(size);
        // SAFETY: the caller supplies a live System allocation and valid size.
        unsafe { System.realloc(pointer, layout, size) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: pointer/layout describe the original System allocation.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn measure<T>(operation: impl FnOnce() -> T) -> (T, (usize, usize)) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            REQUESTS.with(|state| state.set(None));
        }
    }
    REQUESTS.with(|state| state.set(Some((0, 0))));
    let reset = Reset;
    let result = operation();
    let requests = REQUESTS.with(|state| state.get().unwrap());
    drop(reset);
    (result, requests)
}

fn encoded<F: Field>(codec: &ReedSolomon<F>, len: usize) -> Vec<Vec<F::Elem>> {
    let mut shards: Vec<_> = (0..codec.total_shard_count())
        .map(|index| {
            (0..len)
                .map(|offset| F::nth((index * 37 + offset * 19 + 1) % F::ORDER))
                .collect()
        })
        .collect();
    codec.encode(&mut shards).unwrap();
    shards
}

fn check_classic_contracts<F: Field>()
where
    F::Elem: Send + Sync,
{
    let initial = ReedSolomon::<F>::new(2, 1).unwrap();
    let mut workspace = VerifyWorkspace::new(&initial, 1);
    for mode in [
        MatrixMode::Vandermonde,
        MatrixMode::Cauchy,
        MatrixMode::JerasureLike,
        MatrixMode::Custom,
    ] {
        for fast in [false, true] {
            let parity = if fast { 1 } else { 3 };
            let options = CodecOptions::builder()
                .matrix_mode(mode)
                .fast_one_parity(fast)
                .max_parallel_jobs(2)
                .build();
            let codec = if mode == MatrixMode::Custom {
                let matrix = if fast {
                    vec![vec![F::one(); 4]]
                } else {
                    let reference = ReedSolomon::<F>::new(4, parity).unwrap();
                    (4..4 + parity)
                        .map(|row| {
                            reference
                                .encoding_format()
                                .matrix_row(row)
                                .unwrap()
                                .to_vec()
                        })
                        .collect()
                };
                ReedSolomon::<F>::with_custom_matrix(4, parity, &matrix, options).unwrap()
            } else {
                ReedSolomon::<F>::with_options(4, parity, options).unwrap()
            };
            for len in [1, 65, 4097] {
                let mut shards = encoded(&codec, len);
                assert!(
                    codec
                        .verify_with_workspace_par(&shards, &mut workspace)
                        .unwrap()
                );
                assert_eq!(workspace.parity_shards(), parity);
                assert_eq!(workspace.shard_len(), Some(len));
                for offset in [0, len - 1] {
                    shards[4][offset] = F::add(shards[4][offset], F::one());
                    assert!(
                        !codec
                            .verify_with_workspace_par(&shards, &mut workspace)
                            .unwrap()
                    );
                    assert!(!codec.verify_par(&shards).unwrap());
                    shards[4][offset] = F::add(shards[4][offset], F::one());
                }
            }
        }
    }
}

#[test]
fn generic_parallel_workspace_preserves_matrix_fast_and_corruption_contracts() {
    check_classic_contracts::<rustfs_erasure_codec::galois_8::Field>();
    check_classic_contracts::<rustfs_erasure_codec::galois_16::Field>();
}

#[test]
fn invalid_inputs_do_not_resize_or_overwrite_the_workspace() {
    let codec = rustfs_erasure_codec::galois_8::ReedSolomon::new(4, 2).unwrap();
    let shards = encoded(&codec, 65);
    let mut workspace = VerifyWorkspace::new(&codec, 65);
    assert!(
        codec
            .verify_with_workspace_par(&shards, &mut workspace)
            .unwrap()
    );
    let before = workspace.clone();
    let mut mismatched = vec![vec![1; 128]; 6];
    mismatched[5].pop();
    for (invalid, error) in [
        (vec![], Error::TooFewShards),
        (vec![vec![1; 128]; 5], Error::TooFewShards),
        (vec![vec![1; 128]; 7], Error::TooManyShards),
        (vec![vec![]; 6], Error::EmptyShard),
        (mismatched, Error::IncorrectShardSize),
    ] {
        assert_eq!(
            codec.verify_with_workspace(&invalid, &mut workspace),
            Err(error)
        );
        assert_eq!(workspace, before);
        assert_eq!(
            codec.verify_with_workspace_par(&invalid, &mut workspace),
            Err(error)
        );
        assert_eq!(workspace, before);
    }
}

#[test]
fn misaligned_leopard_verification_rejects_before_allocating_or_resizing() {
    for family in [CodecFamily::LeopardGF8, CodecFamily::LeopardGF16] {
        if family == CodecFamily::LeopardGF16 && cfg!(target_endian = "big") {
            continue;
        }
        let codec = rustfs_erasure_codec::galois_8::ReedSolomon::with_options(
            4,
            2,
            CodecOptions::builder().codec_family(family).build(),
        )
        .unwrap();
        let mut workspace = VerifyWorkspace::new(&codec, 64);
        assert!(
            codec
                .verify_with_workspace(&encoded(&codec, 64), &mut workspace)
                .unwrap()
        );
        let before = workspace.clone();
        let shard = vec![0xa5; 256 * 1024 + 1];
        let invalid = [shard.as_slice(); 6];
        for entry in 0..4 {
            let (result, allocated) = measure(|| match entry {
                0 => codec.verify_with_workspace(&invalid, &mut workspace),
                1 => codec.verify_with_workspace_par(&invalid, &mut workspace),
                2 => codec.verify(&invalid),
                _ => codec.verify_par(&invalid),
            });
            assert_eq!(result, Err(Error::IncorrectShardSize));
            assert_eq!(allocated, (0, 0), "{family:?} entry {entry}");
            assert_eq!(workspace, before);
        }
    }
}

#[test]
fn large_classic_verification_bounds_scratch_and_checks_partial_stripes() {
    fn check<F: Field>(fast: bool)
    where
        F::Elem: Send + Sync,
    {
        let parity = if fast { 1 } else { 2 };
        let codec = ReedSolomon::<F>::with_options(
            4,
            parity,
            CodecOptions::builder()
                .fast_one_parity(fast)
                .max_parallel_jobs(1)
                .build(),
        )
        .unwrap();
        let stripe = 256 * 1024;
        let len = 2 * stripe + 17;
        let mut shards = encoded(&codec, len);
        let mut buffer = vec![vec![F::zero(); len]; parity];
        assert!(codec.verify(&shards).unwrap());
        let (valid, (calls, bytes)) = measure(|| codec.verify(&shards));
        assert_eq!(valid, Ok(true));
        eprintln!(
            "RSE_CLASSIC_VERIFY order={} parity={parity} len={len} calls={calls} bytes={bytes}",
            F::ORDER
        );
        assert!(
            calls <= 1 && bytes <= stripe * parity * size_of::<F::Elem>(),
            "{calls} allocations, {bytes} bytes"
        );
        if !fast {
            assert!(codec.verify_par(&shards).unwrap());
            // In debug builds the policy's environment lookup can allocate
            // on Windows. Charge it separately from the parity storage.
            let (decision, policy) = measure(|| codec.parallel_policy(len, parity));
            assert!(!decision.use_parallel);
            let (valid, adaptive) = measure(|| codec.verify_par(&shards));
            assert_eq!(valid, Ok(true));
            assert_eq!(adaptive, (calls + policy.0, bytes + policy.1));
        }
        for (row, offset) in [(4, 0), (0, stripe - 1), (4, stripe), (3 + parity, len - 1)] {
            let saved = shards[row][offset];
            shards[row][offset] = F::add(saved, F::one());
            assert_eq!(codec.verify(&shards), Ok(false), "{row} at {offset}");
            assert_eq!(codec.verify_par(&shards), Ok(false), "{row} at {offset}");
            assert_eq!(codec.verify_with_buffer(&shards, &mut buffer), Ok(false));
            shards[row][offset] = saved;
        }
        shards[4][0] = F::add(shards[4][0], F::one());
        shards.last_mut().unwrap().pop();
        assert_eq!(codec.verify(&shards), Err(Error::IncorrectShardSize));
    }
    for fast in [false, true] {
        check::<rustfs_erasure_codec::galois_8::Field>(fast);
        check::<rustfs_erasure_codec::galois_16::Field>(fast);
    }
}

#[test]
fn small_verify_validates_late_lengths_before_reporting_corruption() {
    fn check<F: Field>() {
        let codec = ReedSolomon::<F>::new(4, 2).unwrap();
        for len in [2048, 2049, 4096, 4097] {
            let mut shards = encoded(&codec, len);
            shards[4][0] = F::add(shards[4][0], F::one());
            shards[5].pop();
            let before = shards.clone();
            assert_eq!(codec.verify(&shards), Err(Error::IncorrectShardSize));
            assert_eq!(shards, before);
        }
    }
    check::<rustfs_erasure_codec::galois_8::Field>();
    check::<rustfs_erasure_codec::galois_16::Field>();
}

#[test]
fn workspace_follows_the_existing_parallel_and_leopard_dispatch() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    pool.install(|| {
        fn parallel<F: Field>()
        where
            F::Elem: Send + Sync,
        {
            let codec = ReedSolomon::<F>::with_options(
                4,
                3,
                CodecOptions::builder().max_parallel_jobs(2).build(),
            )
            .unwrap();
            let mut shards = encoded(&codec, 512 * 1024 + 1);
            let decision = codec.parallel_policy(shards[0].len(), 3);
            assert!(decision.jobs <= 2);
            println!(
                "VERIFY_WORKSPACE_DISPATCH field_order={} parallel={} jobs={}",
                F::ORDER,
                decision.use_parallel,
                decision.jobs
            );
            let mut workspace = VerifyWorkspace::new(&codec, shards[0].len());
            assert!(
                codec
                    .verify_with_workspace_par(&shards, &mut workspace)
                    .unwrap()
            );
            shards[6][512 * 1024] = F::add(shards[6][512 * 1024], F::one());
            assert!(
                !codec
                    .verify_with_workspace_par(&shards, &mut workspace)
                    .unwrap()
            );
        }
        parallel::<rustfs_erasure_codec::galois_8::Field>();
        parallel::<rustfs_erasure_codec::galois_16::Field>();
    });
    for (family, parity) in [
        (CodecFamily::LeopardGF8, 1),
        (CodecFamily::LeopardGF8, 2),
        (CodecFamily::LeopardGF16, 1),
        (CodecFamily::LeopardGF16, 2),
    ] {
        if family == CodecFamily::LeopardGF16 && cfg!(target_endian = "big") {
            continue;
        }
        let codec = rustfs_erasure_codec::galois_8::ReedSolomon::with_options(
            4,
            parity,
            CodecOptions::builder()
                .codec_family(family)
                .fast_one_parity(parity == 1)
                .build(),
        )
        .unwrap();
        let mut shards = encoded(&codec, 128);
        let mut workspace = VerifyWorkspace::new(&codec, 64);
        assert!(
            codec
                .verify_with_workspace_par(&shards, &mut workspace)
                .unwrap()
        );
        shards.last_mut().unwrap()[127] ^= 1;
        assert!(
            !codec
                .verify_with_workspace_par(&shards, &mut workspace)
                .unwrap()
        );
        assert_eq!(
            codec.verify_with_workspace_opt(&shards, &mut workspace),
            codec.verify_par(&shards)
        );
    }
}

#[test]
fn repeated_workspace_verification_matches_caller_buffer_allocation_cost() {
    fn check<F: Field>()
    where
        F::Elem: Send + Sync,
    {
        for (data, parity, len) in [(4, 2, 32 * 1024), (2, 33, 65), (10, 4, 1024 * 1024)] {
            let codec = ReedSolomon::<F>::with_options(
                data,
                parity,
                CodecOptions::builder().max_parallel_jobs(1).build(),
            )
            .unwrap();
            let shards = encoded(&codec, len);
            let mut buffer = vec![vec![F::zero(); len]; parity];
            let mut workspace = VerifyWorkspace::new(&codec, len);
            assert!(codec.verify_par(&shards).unwrap());
            assert!(codec.verify_with_buffer_par(&shards, &mut buffer).unwrap());
            assert!(
                codec
                    .verify_with_workspace_par(&shards, &mut workspace)
                    .unwrap()
            );
            for repetition in 0..3 {
                let (valid, ordinary) = measure(|| codec.verify_par(&shards));
                assert!(valid.unwrap());
                let (valid, caller) =
                    measure(|| codec.verify_with_buffer_par(&shards, &mut buffer));
                assert!(valid.unwrap());
                let (valid, reused) =
                    measure(|| codec.verify_with_workspace_par(&shards, &mut workspace));
                assert!(valid.unwrap());
                assert_eq!(
                    reused, caller,
                    "workspace adds no per-call storage requests"
                );
                assert!(ordinary.0 > reused.0 && ordinary.1 > reused.1);
                if !cfg!(debug_assertions) {
                    assert_eq!(reused, (0, 0));
                }
                println!(
                    "VERIFY_WORKSPACE_RESOURCE field_order={} data={data} parity={parity} elements={len} repetition={repetition} ordinary_calls={} ordinary_bytes={} buffer_calls={} buffer_bytes={} workspace_calls={} workspace_bytes={}",
                    F::ORDER,
                    ordinary.0,
                    ordinary.1,
                    caller.0,
                    caller.1,
                    reused.0,
                    reused.1
                );
            }
        }
    }
    check::<rustfs_erasure_codec::galois_8::Field>();
    check::<rustfs_erasure_codec::galois_16::Field>();
}

#[test]
fn small_classic_verify_keeps_reusable_scratch_and_corruption_contracts() {
    struct ThreeByteField;
    impl ThreeByteField {
        fn wrap(value: u8) -> [u8; 3] {
            [value, value.rotate_left(1), value.rotate_left(3)]
        }
    }
    impl Field for ThreeByteField {
        const ORDER: usize = 256;
        type Elem = [u8; 3];

        fn add(a: Self::Elem, b: Self::Elem) -> Self::Elem {
            Self::wrap(rustfs_erasure_codec::galois_8::Field::add(a[0], b[0]))
        }
        fn mul(a: Self::Elem, b: Self::Elem) -> Self::Elem {
            Self::wrap(rustfs_erasure_codec::galois_8::Field::mul(a[0], b[0]))
        }
        fn div(a: Self::Elem, b: Self::Elem) -> Self::Elem {
            Self::wrap(rustfs_erasure_codec::galois_8::Field::div(a[0], b[0]))
        }
        fn exp(value: Self::Elem, n: usize) -> Self::Elem {
            Self::wrap(rustfs_erasure_codec::galois_8::Field::exp(value[0], n))
        }
        fn zero() -> Self::Elem {
            Self::wrap(rustfs_erasure_codec::galois_8::Field::zero())
        }
        fn one() -> Self::Elem {
            Self::wrap(rustfs_erasure_codec::galois_8::Field::one())
        }
        fn nth_internal(n: usize) -> Self::Elem {
            Self::wrap(rustfs_erasure_codec::galois_8::Field::nth_internal(n))
        }
    }

    fn check<F: Field>() {
        for mode in [
            MatrixMode::Vandermonde,
            MatrixMode::Cauchy,
            MatrixMode::JerasureLike,
            MatrixMode::Custom,
        ] {
            let options = CodecOptions::builder().matrix_mode(mode).build();
            let codec = if mode == MatrixMode::Custom {
                let reference = ReedSolomon::<F>::new(4, 2).unwrap();
                let rows: Vec<_> = (4..6)
                    .map(|row| {
                        reference
                            .encoding_format()
                            .matrix_row(row)
                            .unwrap()
                            .to_vec()
                    })
                    .collect();
                ReedSolomon::<F>::with_custom_matrix(4, 2, &rows, options).unwrap()
            } else {
                ReedSolomon::<F>::with_options(4, 2, options).unwrap()
            };
            for len in [2047, 2048, 2049, 4096] {
                let mut shards = encoded(&codec, len);
                let mut scratch = vec![vec![F::zero(); len]; 2];
                assert!(codec.verify(&shards).unwrap());
                assert!(codec.verify_with_buffer(&shards, &mut scratch).unwrap());

                let (valid, ordinary) = measure(|| codec.verify(&shards));
                assert!(valid.unwrap());
                let (valid, reusable) = measure(|| codec.verify_with_buffer(&shards, &mut scratch));
                assert!(valid.unwrap());
                assert_eq!(reusable, (0, 0), "reusable buffer at length {len}");
                println!(
                    "SMALL_VERIFY_RESOURCE field_order={} mode={mode:?} elements={len} ordinary_calls={} ordinary_bytes={} reusable_calls={} reusable_bytes={}",
                    F::ORDER,
                    ordinary.0,
                    ordinary.1,
                    reusable.0,
                    reusable.1
                );

                for row in [4, 5] {
                    for offset in [0, len - 1] {
                        shards[row][offset] = F::add(shards[row][offset], F::one());
                        assert!(!codec.verify(&shards).unwrap());
                        assert!(!codec.verify_with_buffer(&shards, &mut scratch).unwrap());
                        shards[row][offset] = F::add(shards[row][offset], F::one());
                    }
                }
            }
        }
    }
    check::<rustfs_erasure_codec::galois_8::Field>();
    check::<rustfs_erasure_codec::galois_16::Field>();
    check::<ThreeByteField>();
}

#[test]
fn fast_single_parity_verification_reuses_the_classic_inline_scratch_budget() {
    fn check<F: Field>() -> bool
    where
        F::Elem: Send + Sync,
    {
        let mut budget_met = true;
        let codec = ReedSolomon::<F>::with_options(
            4,
            1,
            CodecOptions::builder()
                .fast_one_parity(true)
                .max_parallel_jobs(1)
                .build(),
        )
        .unwrap();
        for len in [1, 65, 4096, 4097] {
            let mut shards = encoded(&codec, len);
            assert!(codec.verify(&shards).unwrap());
            assert!(codec.verify_par(&shards).unwrap());
            for repetition in 0..3 {
                let (valid, serial) = measure(|| codec.verify(&shards));
                assert!(valid.unwrap());
                let (valid, parallel) = measure(|| codec.verify_par(&shards));
                assert!(valid.unwrap());
                println!(
                    "FAST_VERIFY_RESOURCE field_order={} elements={len} repetition={repetition} serial_calls={} serial_bytes={} parallel_calls={} parallel_bytes={}",
                    F::ORDER,
                    serial.0,
                    serial.1,
                    parallel.0,
                    parallel.1
                );
                budget_met &= serial == parallel && (len > 4096 || serial == (0, 0));
            }
            for offset in [0, len - 1] {
                shards[4][offset] = F::add(shards[4][offset], F::one());
                assert!(!codec.verify(&shards).unwrap());
                assert!(!codec.verify_par(&shards).unwrap());
                shards[4][offset] = F::add(shards[4][offset], F::one());
            }
        }
        budget_met
    }
    let gf8 = check::<rustfs_erasure_codec::galois_8::Field>();
    let gf16 = check::<rustfs_erasure_codec::galois_16::Field>();
    assert!(
        gf8 && gf16,
        "fast verification must share the ordinary inline scratch budget"
    );
}

#[test]
fn parity_corruption_cannot_hide_a_later_invalid_shard_or_mutate_scratch() {
    fn check<F: Field>()
    where
        F::Elem: Send + Sync,
    {
        for fast in [false, true] {
            let parity = if fast { 1 } else { 3 };
            let codec = ReedSolomon::<F>::with_options(
                4,
                parity,
                CodecOptions::builder()
                    .fast_one_parity(fast)
                    .max_parallel_jobs(1)
                    .build(),
            )
            .unwrap();
            let mut shards = encoded(&codec, 65);
            shards[4][0] = F::add(shards[4][0], F::one());
            shards.last_mut().unwrap().pop();
            let mut buffer = vec![vec![F::nth(23); 65]; parity];
            let before = buffer.clone();
            let other = ReedSolomon::<F>::new(2, 1).unwrap();
            let mut workspace = VerifyWorkspace::new(&other, 1);
            for api in 0..6 {
                let (result, requests) = measure(|| match api {
                    0 => codec.verify(&shards),
                    1 => codec.verify_with_buffer(&shards, &mut buffer),
                    2 => codec.verify_with_workspace(&shards, &mut workspace),
                    3 => codec.verify_par(&shards),
                    4 => codec.verify_with_buffer_par(&shards, &mut buffer),
                    5 => codec.verify_with_workspace_par(&shards, &mut workspace),
                    _ => unreachable!(),
                });
                assert_eq!(result, Err(Error::IncorrectShardSize));
                assert_eq!(
                    requests,
                    (0, 0),
                    "invalid input must precede scratch preparation"
                );
                assert!(buffer == before);
                assert_eq!(workspace.parity_shards(), 1);
                assert_eq!(workspace.shard_len(), Some(1));
            }
        }
    }
    check::<rustfs_erasure_codec::galois_8::Field>();
    check::<rustfs_erasure_codec::galois_16::Field>();
}

#[test]
fn ordinary_verify_reserves_only_the_known_wide_view_count() {
    fn check<F: Field>() -> bool
    where
        F::Elem: Send + Sync,
    {
        let codec = ReedSolomon::<F>::with_options(
            2,
            33,
            CodecOptions::builder()
                .fast_one_parity(false)
                .max_parallel_jobs(1)
                .build(),
        )
        .unwrap();
        let mut shards = encoded(&codec, 65);
        let mut buffer = vec![vec![F::zero(); 65]; 33];
        let view_bytes = 33 * size_of::<&mut [F::Elem]>();
        let mut bounded = true;
        for repetition in 0..3 {
            for (condition, position) in [
                ("valid", None),
                ("head", Some((2, 0))),
                ("tail", Some((34, 64))),
            ] {
                if let Some((row, offset)) = position {
                    shards[row][offset] = F::add(shards[row][offset], F::one());
                }
                let expected = position.is_none();
                let (serial, serial_count) = measure(|| codec.verify(&shards));
                let (parallel, parallel_count) = measure(|| codec.verify_par(&shards));
                let (direct, direct_count) =
                    measure(|| codec.verify_with_buffer(&shards, &mut buffer));
                let (direct_par, direct_par_count) =
                    measure(|| codec.verify_with_buffer_par(&shards, &mut buffer));
                for result in [serial, parallel, direct, direct_par] {
                    assert_eq!(result.unwrap(), expected);
                }
                bounded &= serial_count.0 <= direct_count.0 + 1
                    && serial_count.1 <= direct_count.1 + view_bytes;
                bounded &= parallel_count.0 <= direct_par_count.0 + 1
                    && parallel_count.1 <= direct_par_count.1 + view_bytes;
                println!(
                    "VERIFY_VIEW_RESOURCE field_order={} repetition={repetition} condition={condition} view_budget={view_bytes} serial_calls={} serial_bytes={} parallel_calls={} parallel_bytes={} buffer_calls={} buffer_bytes={} buffer_par_calls={} buffer_par_bytes={}",
                    F::ORDER,
                    serial_count.0,
                    serial_count.1,
                    parallel_count.0,
                    parallel_count.1,
                    direct_count.0,
                    direct_count.1,
                    direct_par_count.0,
                    direct_par_count.1
                );
                if let Some((row, offset)) = position {
                    shards[row][offset] = F::add(shards[row][offset], F::one());
                }
            }
        }
        bounded
    }
    let gf8 = check::<rustfs_erasure_codec::galois_8::Field>();
    let gf16 = check::<rustfs_erasure_codec::galois_16::Field>();
    assert!(
        gf8 && gf16,
        "ordinary verify over-reserved wide reference storage"
    );
}

#[test]
fn classic_single_data_paths_respect_parity_coefficients() {
    fn check<F: Field>()
    where
        F::Elem: Send + Sync,
    {
        let single = ReedSolomon::<F>::new(1, 1).unwrap();
        let weighted =
            ReedSolomon::<F>::with_custom_matrix(1, 1, &[vec![F::nth(2)]], CodecOptions::default())
                .unwrap();
        let identity = ReedSolomon::<F>::with_options(
            1,
            3,
            CodecOptions::builder().max_parallel_jobs(1).build(),
        )
        .unwrap();
        let mixed = ReedSolomon::<F>::with_custom_matrix(
            1,
            3,
            &[vec![F::one()], vec![F::nth(2)], vec![F::one()]],
            CodecOptions::builder().max_parallel_jobs(1).build(),
        )
        .unwrap();
        let len = 16 * 1024;
        for (codec, copies) in [
            (single, true),
            (weighted, false),
            (identity, true),
            (mixed, false),
        ] {
            let mut shards = encoded(&codec, len);
            let expected_parity = shards[1..].to_vec();
            for (index, output) in expected_parity.iter().enumerate() {
                let coefficient = codec.encoding_format().matrix_row(index + 1).unwrap()[0];
                assert!(
                    output
                        .iter()
                        .copied()
                        .eq(shards[0].iter().map(|&value| F::mul(coefficient, value)))
                );
            }
            let mut output = vec![vec![F::zero(); len]; codec.parity_shard_count()];
            codec.encode_sep(&shards[..1], &mut output).unwrap();
            assert_eq!(output, expected_parity);
            output.last_mut().unwrap().pop();
            let before = output.clone();
            assert_eq!(
                codec.encode_sep(&shards[..1], &mut output),
                Err(Error::IncorrectShardSize)
            );
            assert_eq!(output, before);
            assert_eq!(shards[1..].iter().all(|row| row == &shards[0]), copies);

            let (serial, serial_allocations) = measure(|| codec.verify(&shards));
            let (parallel, parallel_allocations) = measure(|| codec.verify_par(&shards));
            assert_eq!(serial, Ok(true));
            assert_eq!(parallel, Ok(true));
            if copies {
                assert_eq!(serial_allocations, (0, 0));
                assert_eq!(parallel_allocations, (0, 0));
            }

            let last = shards.last_mut().unwrap();
            last[len - 1] = F::add(last[len - 1], F::one());
            assert_eq!(codec.verify(&shards), Ok(false));
            assert_eq!(codec.verify_par(&shards), Ok(false));

            let mut buffer = vec![vec![F::zero(); len]; codec.parity_shard_count()];
            assert_eq!(codec.verify_with_buffer(&shards, &mut buffer), Ok(false));
            assert_eq!(buffer, expected_parity);
            shards.last_mut().unwrap().pop();
            assert_eq!(codec.verify(&shards), Err(Error::IncorrectShardSize));
            assert_eq!(codec.verify_par(&shards), Err(Error::IncorrectShardSize));
        }
    }

    check::<rustfs_erasure_codec::galois_8::Field>();
    check::<rustfs_erasure_codec::galois_16::Field>();
}

#[test]
fn leopard_verify_bounds_parity_scratch_allocations() {
    for (family, parity) in [
        (CodecFamily::LeopardGF8, 2),
        (CodecFamily::LeopardGF16, 1),
        (CodecFamily::LeopardGF16, 4),
    ] {
        if family == CodecFamily::LeopardGF16 && cfg!(target_endian = "big") {
            continue;
        }
        let codec = rustfs_erasure_codec::galois_8::ReedSolomon::with_options(
            8,
            parity,
            CodecOptions::builder().codec_family(family).build(),
        )
        .unwrap();
        for len in [64, 128, 256, 320, 512, 576, 1024, 1088, 4160] {
            let mut shards = encoded(&codec, len);
            let mut buffer = vec![vec![0; len]; parity];
            assert!(codec.verify_with_buffer(&shards, &mut buffer).unwrap());
            assert!(codec.verify(&shards).unwrap());
            let (valid, (calls, bytes)) =
                measure(|| codec.verify_with_buffer(&shards, &mut buffer));
            assert_eq!(valid, Ok(true));

            let expected = if (parity == 1 && len == 64) || (parity > 1 && parity * len <= 1024) {
                (calls, bytes)
            } else {
                (calls + 1, bytes + parity * len)
            };
            let (valid, allocation) = measure(|| codec.verify(&shards));
            assert_eq!(valid, Ok(true));
            assert_eq!(
                allocation, expected,
                "{family:?}, {parity} parity, {len} bytes"
            );
            shards[8 + parity - 1][len - 1] ^= 1;
            assert_eq!(codec.verify(&shards), Ok(false));
            assert_eq!(codec.verify_par(&shards), Ok(false));
        }
    }
}

#[cfg(target_endian = "little")]
#[test]
fn leopard_gf16_parallel_verify_preserves_caller_scratch_and_detects_corruption() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    for (data, parity, len) in [
        (16, 4, 256 * 1024 + 64),
        (16, 4, 1024 * 1024 + 64),
        (8, 1, 256 * 1024),
    ] {
        let codec = rustfs_erasure_codec::galois_8::ReedSolomon::with_options(
            data,
            parity,
            CodecOptions::builder()
                .codec_family(CodecFamily::LeopardGF16)
                .max_parallel_jobs(4)
                .build(),
        )
        .unwrap();
        let mut shards = encoded(&codec, len);
        let expected = shards[data..].to_vec();
        let mut buffer = vec![vec![0xa5; len]; parity];
        let mut workspace = VerifyWorkspace::new(&codec, len);
        pool.install(|| {
            assert!(codec.verify_par(&shards).unwrap());
            assert!(
                codec
                    .verify_with_workspace_par(&shards, &mut workspace)
                    .unwrap()
            );
            assert!(codec.verify_with_buffer_par(&shards, &mut buffer).unwrap());
            assert_eq!(buffer, expected);

            // Challenge the first comparison on the large parallel path.
            let corrupt = if len > 1024 * 1024 {
                data
            } else {
                data + parity - 1
            };
            shards[corrupt][len - 1] ^= 1;
            for output in &mut buffer {
                output.fill(0xa5);
            }
            assert!(!codec.verify_par(&shards).unwrap());
            assert!(
                !codec
                    .verify_with_workspace_par(&shards, &mut workspace)
                    .unwrap()
            );
            assert!(!codec.verify_with_buffer_par(&shards, &mut buffer).unwrap());
            assert_eq!(buffer, expected);

            buffer.last_mut().unwrap().pop();
            let before = buffer.clone();
            assert_eq!(
                codec.verify_with_buffer_par(&shards, &mut buffer),
                Err(Error::IncorrectShardSize)
            );
            assert_eq!(buffer, before);
        });
    }
}

#[test]
fn parallel_fast_parity_verify_refreshes_scratch_after_corruption() {
    let data = 8;
    let len = 4 * 1024 * 1024 + 13;
    let codec = rustfs_erasure_codec::galois_8::ReedSolomon::with_options(
        data,
        1,
        CodecOptions::builder()
            .fast_one_parity(true)
            .max_parallel_jobs(2)
            .build(),
    )
    .unwrap();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    let mut shards = encoded(&codec, len);
    let expected = shards[data].clone();
    let mut output = vec![0xa5; len + 2];
    let mut workspace = VerifyWorkspace::new(&codec, len - 1);

    pool.install(|| {
        assert_eq!(
            codec.verify_with_workspace_par(&shards, &mut workspace),
            Ok(true)
        );
        let prepared = workspace.clone();
        // For this ragged length, rounding half a shard up adds 64 KiB.
        let second_range = 16 * 1024 + 2 * 1024 * 1024 + 64 * 1024;
        for offset in [0, 16 * 1024, second_range, len - 1] {
            shards[data][offset] ^= 1;
            output[1..=len].fill(0);
            assert_eq!(
                codec.verify_with_buffer_par(&shards, &mut [&mut output[1..=len]]),
                Ok(false)
            );
            assert_eq!(&output[1..=len], expected.as_slice());
            assert_eq!([output[0], output[len + 1]], [0xa5; 2]);
            assert_eq!(
                codec.verify_with_workspace_par(&shards, &mut workspace),
                Ok(false)
            );
            assert_eq!(workspace, prepared);
            assert_eq!(codec.verify_par(&shards), Ok(false));
            shards[data][offset] ^= 1;
        }
        assert_eq!(codec.verify_par(&shards), Ok(true));
        #[cfg(debug_assertions)]
        assert!(
            std::env::var_os("RS_PARALLEL_POLICY_DEBUG").is_none(),
            "allocation controls require policy logging to be disabled"
        );
        let (decision, policy_allocation) = measure(|| codec.parallel_policy(len, 1));
        let (verified, allocation) = measure(|| codec.verify_par(&shards));
        assert_eq!(verified, Ok(true));
        if cfg!(any(target_arch = "aarch64", target_arch = "x86_64")) && decision.use_parallel {
            // The debug environment lookup can allocate a UTF-16 key on Windows.
            // Account for that one policy query and require no additional scratch.
            if !cfg!(debug_assertions) {
                assert_eq!(policy_allocation, (0, 0));
            }
            assert_eq!(allocation, policy_allocation);
        }
    });
}

#[cfg(target_endian = "little")]
#[test]
fn large_leopard_gf16_verify_par_bounds_scratch_and_checks_last_stripe() {
    let codec = rustfs_erasure_codec::galois_8::ReedSolomon::with_options(
        6,
        2,
        CodecOptions::builder()
            .codec_family(CodecFamily::LeopardGF16)
            .max_parallel_jobs(1)
            .build(),
    )
    .unwrap();
    let len = 2 * 1024 * 1024 + 64;
    let mut shards = encoded(&codec, len);
    assert!(codec.verify_par(&shards).unwrap());

    let (valid, (_, bytes)) = measure(|| codec.verify_par(&shards));
    assert!(valid.unwrap());
    // Two parity shards share 1 MiB per stripe plus inline view tables.
    let stripe_scratch = 2 * 1024 * 1024;
    assert!(bytes >= stripe_scratch && bytes <= stripe_scratch + 4096);

    let whole = rustfs_erasure_codec::galois_8::ReedSolomon::with_options(
        6,
        2,
        CodecOptions::builder()
            .codec_family(CodecFamily::LeopardGF16)
            .max_parallel_jobs(2)
            .min_parallel_shard_bytes(2 * 1024 * 1024)
            .build(),
    )
    .unwrap();
    let (valid, (_, bytes)) = measure(|| whole.verify_par(&shards));
    assert!(valid.unwrap());
    assert!(bytes >= 2 * len);

    shards.last_mut().unwrap()[len - 1] ^= 1;
    assert!(!codec.verify_par(&shards).unwrap());
}

#[cfg(target_endian = "little")]
#[test]
fn large_leopard_gf16_single_parity_verify_reuses_stripe_scratch() {
    let codec = rustfs_erasure_codec::galois_8::ReedSolomon::with_options(
        8,
        1,
        CodecOptions::builder()
            .codec_family(CodecFamily::LeopardGF16)
            .max_parallel_jobs(1)
            .build(),
    )
    .unwrap();
    let len = 4 * 1024 * 1024 + 64;
    let mut shards = encoded(&codec, len);
    let (valid, allocation) = measure(|| codec.verify_par(&shards));
    assert_eq!(valid, Ok(true));
    assert_eq!(allocation, (1, 256 * 1024));

    for offset in [0, len - 1] {
        shards[8][offset] ^= 1;
        assert_eq!(codec.verify_par(&shards), Ok(false));
        shards[8][offset] ^= 1;
    }
    shards[0].pop();
    assert_eq!(codec.verify_par(&shards), Err(Error::IncorrectShardSize));
}

struct RejectFirstByteView<const LEN: usize>;

impl<const LEN: usize> Field for RejectFirstByteView<LEN> {
    const ORDER: usize = 256;
    type Elem = u8;

    fn add(a: u8, b: u8) -> u8 {
        rustfs_erasure_codec::galois_8::add(a, b)
    }
    fn mul(a: u8, b: u8) -> u8 {
        rustfs_erasure_codec::galois_8::mul(a, b)
    }
    fn div(a: u8, b: u8) -> u8 {
        rustfs_erasure_codec::galois_8::div(a, b)
    }
    fn exp(a: u8, n: usize) -> u8 {
        rustfs_erasure_codec::galois_8::exp(a, n)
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
        (slice.len() != LEN || slice.first() != Some(&0xa7)).then_some(slice)
    }
    fn as_gf8_slice_mut(slice: &mut [u8]) -> Option<&mut [u8]> {
        Some(slice)
    }
}

#[cfg(target_endian = "little")]
#[test]
fn striped_leopard_verify_checks_late_byte_views_after_a_mismatch() {
    let codec = ReedSolomon::<RejectFirstByteView<64>>::with_options(
        6,
        2,
        CodecOptions::builder()
            .codec_family(CodecFamily::LeopardGF16)
            .max_parallel_jobs(1)
            .build(),
    )
    .unwrap();
    let len = 2 * 1024 * 1024 + 64;
    let mut shards = encoded(&codec, len);
    shards[6][0] ^= 1;
    assert_eq!(codec.verify_par(&shards), Ok(false));

    shards[0][len - 64] = 0xa7;
    assert_eq!(
        codec.verify_par(&shards),
        Err(Error::UnsupportedCodecFamily)
    );
}

#[test]
fn classic_parallel_verify_falls_back_when_the_parity_byte_view_is_unavailable() {
    const LEN: usize = 4 * 1024 * 1024 + 13;
    let codec = ReedSolomon::<RejectFirstByteView<LEN>>::with_options(
        4,
        1,
        CodecOptions::builder()
            .fast_one_parity(true)
            .max_parallel_jobs(2)
            .build(),
    )
    .unwrap();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    let mut shards = encoded(&codec, LEN);
    let delta = shards[4][0] ^ 0xa7;
    shards[0][0] ^= delta;
    shards[4][0] = 0xa7;

    pool.install(|| {
        let (verified, (_, bytes)) = measure(|| codec.verify_par(&shards));
        assert_eq!(verified, Ok(true));
        assert!(bytes >= LEN);
    });
}

#[test]
fn repeated_classic_opt_reuses_private_bounded_scratch() {
    let codec = rustfs_erasure_codec::galois_8::ReedSolomon::with_options(
        4,
        2,
        CodecOptions::builder().max_parallel_jobs(1).build(),
    )
    .unwrap();
    for len in [65536, 2 * 1024 * 1024 + 17, 65536] {
        let mut shards = encoded(&codec, len);
        assert_eq!(codec.verify_opt(&shards), Ok(true));
        let (_, policy) = measure(|| codec.parallel_policy(len, 2));
        for offset in [0, len - 1] {
            shards[4][offset] ^= 1;
            let (valid, allocations) = measure(|| codec.verify_opt(&shards));
            assert_eq!(valid, Ok(false));
            assert_eq!(
                allocations, policy,
                "warmed verify_opt must not reserve scratch at {len}"
            );
            shards[4][offset] ^= 1;
            assert_eq!(codec.verify_opt(&shards), Ok(true));
        }
    }
}

#[test]
fn opt_checks_prefix_body_tail_and_late_validation_before_returning() {
    use rustfs_erasure_codec::galois_8::ReedSolomon;
    let codec =
        ReedSolomon::with_options(10, 4, CodecOptions::builder().max_parallel_jobs(2).build())
            .unwrap();
    let len = 2 * 1024 * 1024 + 16384 + 13;
    let mut shards = encoded(&codec, len);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    pool.install(|| {
        let decision = codec.verify_parallel_policy(len);
        assert_eq!(codec.verify_opt(&shards), Ok(true));
        for (row, pos) in [
            (10, 0),
            (0, 16383),
            (11, 16384),
            (9, 16385),
            (12, len / 2),
            (11, 16384 + 1024 * 1024 - 1),
            (12, 16384 + 1024 * 1024),
            (13, len - 1),
        ] {
            shards[row][pos] ^= 1;
            #[cfg(feature = "benchmark-metrics")]
            codec.reset_runtime_profile_stats();
            assert_eq!(codec.verify_opt(&shards), Ok(false), "row {row}, pos {pos}");
            #[cfg(feature = "benchmark-metrics")]
            if decision.use_parallel && pos < 16384 {
                let stats = codec.runtime_profile_stats();
                assert_eq!(stats.parallel_policy_calls, 1);
                assert_eq!(
                    stats.code_some_parallel_calls, 0,
                    "no parallel body on a bad prefix"
                );
            }
            shards[row][pos] ^= 1;
            assert_eq!(codec.verify_opt(&shards), Ok(true));
        }
        assert!(decision.jobs <= 2);
        shards[10][0] ^= 1;
        shards.last_mut().unwrap().pop();
        assert_eq!(codec.verify_opt(&shards), Err(Error::IncorrectShardSize));
        assert_eq!(codec.verify_opt(&shards[..13]), Err(Error::TooFewShards));
    });
}

#[test]
fn verify_threshold_changes_only_matrix_verification() {
    use rustfs_erasure_codec::galois_8::ReedSolomon;
    let len = 512 * 1024 + 1;
    let base = CodecOptions::builder()
        .min_parallel_shard_bytes(65536)
        .max_parallel_jobs(2);
    let regular = ReedSolomon::with_options(4, 3, base.build()).unwrap();
    let limited =
        ReedSolomon::with_options(4, 3, base.min_parallel_verify_shard_bytes(len + 1).build())
            .unwrap();
    assert_eq!(
        regular.parallel_policy(len, 3),
        limited.parallel_policy(len, 3)
    );
    assert_eq!(
        regular.verify_parallel_policy(len),
        regular.parallel_policy(len, 3)
    );
    assert!(!limited.verify_parallel_policy(len).use_parallel);
    assert_eq!(
        limited.verify_parallel_policy(len + 1),
        regular.parallel_policy(len + 1, 3)
    );
    let mut shards = encoded(&regular, len);
    let mut output = vec![vec![0; len]; 3];
    let mut workspace = VerifyWorkspace::new(&limited, 1);
    for expected in [true, false] {
        #[cfg(feature = "benchmark-metrics")]
        limited.reset_runtime_profile_stats();
        assert_eq!(limited.verify_opt(&shards), Ok(expected));
        assert_eq!(limited.verify_par(&shards), Ok(expected));
        assert_eq!(
            limited.verify_with_workspace_par(&shards, &mut workspace),
            Ok(expected)
        );
        assert_eq!(
            limited.verify_with_buffer_par(&shards, &mut output),
            Ok(expected)
        );
        #[cfg(feature = "benchmark-metrics")]
        {
            let stats = limited.runtime_profile_stats();
            assert_eq!(stats.parallel_policy_calls, 4);
            assert_eq!(stats.parallel_policy_parallel, 0);
        }
        shards[4][0] ^= 1;
    }
    assert_eq!(output, shards[4..]);
}

#[test]
fn adaptive_verification_accepts_only_stable_validated_views() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct OnceView(Vec<u8>, AtomicUsize);
    impl AsRef<[u8]> for OnceView {
        fn as_ref(&self) -> &[u8] {
            assert_eq!(self.1.fetch_add(1, Ordering::Relaxed), 0);
            &self.0
        }
    }
    let codec = rustfs_erasure_codec::galois_8::ReedSolomon::new(4, 2).unwrap();
    let shards: Vec<_> = encoded(&codec, 524301)
        .into_iter()
        .map(|s| OnceView(s, AtomicUsize::new(0)))
        .collect();
    assert_eq!(codec.verify_opt(&shards), Ok(true));
}

#[test]
fn concurrent_opt_uses_independent_scratch_for_alternating_layouts() {
    use rustfs_erasure_codec::galois_8::ReedSolomon;
    let codecs = [
        ReedSolomon::new(4, 2).unwrap(),
        ReedSolomon::new(10, 4).unwrap(),
    ];
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(3)
        .build()
        .unwrap();
    pool.scope(|scope| {
        for i in 0..6 {
            let codec = &codecs[i % 2];
            scope.spawn(move |_| {
                for len in [65536, 524301, 65537] {
                    let mut shards = encoded(codec, len);
                    let row = codec.data_shard_count();
                    shards[1][i] ^= 1;
                    codec.encode(&mut shards).unwrap();
                    assert_eq!(codec.verify_opt(&shards), Ok(true));
                    shards[row][len - 1] ^= 1;
                    assert_eq!(codec.verify_opt(&shards), Ok(false));
                }
            });
        }
    });
}

#[test]
fn opt_cold_scratch_is_bounded_and_wide_layouts_fall_back() {
    use rustfs_erasure_codec::galois_8::ReedSolomon;
    std::thread::spawn(|| {
        let codec = ReedSolomon::new(4, 4).unwrap();
        let len = 2 * 1024 * 1024 + 17;
        let mut shards = encoded(&codec, len);
        // A bad prefix keeps the allocation observation local to this thread.
        shards[4][0] ^= 1;
        let (_, policy) = measure(|| codec.verify_parallel_policy(len));
        let (valid, (_, bytes)) = measure(|| codec.verify_opt(&shards));
        assert_eq!(valid, Ok(false));
        assert!(
            bytes <= 4 * 1024 * 1024 + 4 * size_of::<Vec<u8>>() + policy.1,
            "{bytes} bytes reserved"
        );
        let wide = ReedSolomon::new(31, 2).unwrap();
        let mut shards = encoded(&wide, 16385);
        assert_eq!(wide.verify_opt(&shards), Ok(true));
        shards[32][16384] ^= 1;
        assert_eq!(wide.verify_opt(&shards), Ok(false));
    })
    .join()
    .unwrap();
}
