use super::*;
use crate::{CodecOptions, MatrixMode, galois_8, galois_16};

#[cfg(feature = "std")]
#[test]
fn leopard_option_direct_rolls_back_after_decoder_error() {
    let codec = galois_8::ReedSolomon::with_options(
        4,
        3,
        CodecOptions::builder()
            .codec_family(crate::CodecFamily::LeopardGF8)
            .build(),
    )
    .unwrap();
    let mut shards = vec![Some(vec![7; 128]); 7];
    shards[0] = None;
    shards[1] = None;
    shards[4] = None;
    let before = shards.clone();
    let result = codec.reconstruct_leopard_option_direct_with(
        &mut shards,
        |index| index != 1,
        |present, outputs, _| {
            assert!(!present[0] && !present[1] && !present[4]);
            assert_eq!(
                outputs.iter().map(|(index, _)| *index).collect::<Vec<_>>(),
                [0, 4]
            );
            outputs[0].1.fill(0xaa);
            outputs[1].1.fill(0xbb);
            Err(Error::IncorrectShardSize)
        },
    );
    assert_eq!(result, Err(Error::IncorrectShardSize));
    assert_eq!(shards, before);
}

#[cfg(all(feature = "std", panic = "unwind"))]
#[test]
fn leopard_option_direct_rolls_back_when_decoder_unwinds() {
    let codec = galois_8::ReedSolomon::with_options(
        4,
        3,
        CodecOptions::builder()
            .codec_family(crate::CodecFamily::LeopardGF8)
            .build(),
    )
    .unwrap();
    let mut shards = vec![Some(vec![7; 128]); 7];
    shards[0] = None;
    shards[1] = None;
    shards[4] = None;
    let before = shards.clone();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = codec.reconstruct_leopard_option_direct_with(
            &mut shards,
            |index| index != 1,
            |_, outputs, _| {
                outputs[0].1.fill(0xaa);
                outputs[1].1.fill(0xbb);
                panic!("injected decoder panic");
            },
        );
    }));
    assert!(result.is_err());
    assert_eq!(shards, before);
}

#[cfg(all(feature = "std", panic = "unwind"))]
#[test]
fn leopard_generic_preserves_missing_slot_bytes_when_decoder_fails_or_unwinds() {
    #[cfg(target_endian = "little")]
    let families = &[
        crate::CodecFamily::LeopardGF8,
        crate::CodecFamily::LeopardGF16,
    ][..];
    #[cfg(target_endian = "big")]
    let families = &[crate::CodecFamily::LeopardGF8][..];
    for &family in families {
        let codec = galois_8::ReedSolomon::with_options(
            4,
            3,
            CodecOptions::builder().codec_family(family).build(),
        )
        .unwrap();
        let mut slots = vec![crate::ShardSlot::new_present(vec![7; 128]); 7];
        slots[0] = crate::ShardSlot::new_missing(vec![0xa5; 128]);
        slots[1] = crate::ShardSlot::new_missing(vec![0x5a; 128]);
        slots[4] = crate::ShardSlot::new_missing(vec![0x3c; 128]);
        let before = slots.clone();
        let result = codec.reconstruct_leopard_impl(
            &mut slots,
            |index| index != 1,
            |_, outputs, _, _, _| {
                assert_eq!(
                    outputs.iter().map(|(index, _)| *index).collect::<Vec<_>>(),
                    [0, 4]
                );
                outputs[0].1.fill(0x11);
                outputs[1].1.fill(0x22);
                Err(Error::IncorrectShardSize)
            },
        );
        assert_eq!(result, Err(Error::IncorrectShardSize));
        assert_eq!(slots, before, "{family:?} returned error");
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = codec.reconstruct_leopard_impl(
                &mut slots,
                |index| index != 1,
                |_, outputs, _, _, _| {
                    outputs[0].1.fill(0x11);
                    outputs[1].1.fill(0x22);
                    panic!("injected decoder panic");
                },
            );
        }));
        assert!(result.is_err());
        assert_eq!(slots, before, "{family:?} unwound");
    }
}

#[test]
fn leopard_small_staging_publishes_original_storage_after_decoder_reborrows() {
    let codec = galois_8::ReedSolomon::with_options(
        4,
        3,
        CodecOptions::builder()
            .codec_family(crate::CodecFamily::LeopardGF8)
            .build(),
    )
    .unwrap();
    let mut slots = vec![crate::ShardSlot::new_present(vec![7; 64]); 7];
    slots[0] = crate::ShardSlot::new_missing(vec![0xa5; 64]);
    slots[1] = crate::ShardSlot::new_missing(vec![0x5a; 64]);
    codec
        .reconstruct_leopard_impl(
            &mut slots,
            |index| index == 0,
            |_, outputs, _, _, _| {
                outputs[0].1.fill(0x31);
                outputs[0].1 = &mut [];
                Ok(())
            },
        )
        .unwrap();
    assert!(slots[0].is_present());
    assert_eq!(slots[0].as_inner(), &vec![0x31; 64]);
    assert!(!slots[1].is_present());
    assert_eq!(slots[1].as_inner(), &vec![0x5a; 64]);
}

#[test]
fn leopard_small_staging_preserves_sequential_publication_on_rejection() {
    let codec = galois_8::ReedSolomon::with_options(
        4,
        3,
        CodecOptions::builder()
            .codec_family(crate::CodecFamily::LeopardGF8)
            .build(),
    )
    .unwrap();
    let mut slots = vec![crate::ShardSlot::new_present(vec![7; 64]); 7];
    slots[0] = crate::ShardSlot::new_missing(vec![0xa5; 64]);
    slots[1] = crate::ShardSlot::new_missing(vec![0x5a; 63]);
    let result = codec.reconstruct_leopard_impl(
        &mut slots,
        |_| true,
        |_, outputs, _, _, _| {
            outputs[0].1.fill(0x31);
            outputs[1].1.fill(0x42);
            Ok(())
        },
    );
    assert_eq!(result, Err(Error::IncorrectShardSize));
    assert!(slots[0].is_present());
    assert_eq!(slots[0].as_inner(), &vec![0x31; 64]);
    assert!(!slots[1].is_present());
    assert_eq!(slots[1].as_inner(), &vec![0x5a; 63]);
}

fn matches_full_inverse<F: Field>(codec: &crate::ReedSolomon<F>, valid: &[usize]) {
    let n = codec.data_shard_count();
    let mut selected = crate::matrix::Matrix::<F>::new(n, n);
    for (row, &index) in valid.iter().enumerate() {
        for col in 0..n {
            selected.set(row, col, codec.encoding_format().matrix().get(index, col));
        }
    }
    let expected = selected.invert().map_err(|_| Error::InvalidCustomMatrix);
    match (codec.build_data_decode_matrix(valid), expected) {
        (Ok(actual), Ok(expected)) => {
            assert_eq!(actual.row_count(), n);
            for row in 0..n {
                for column in 0..n {
                    assert_eq!(
                        actual.get(row, column),
                        expected.get(row, column),
                        "survivors {valid:?}, row {row}, column {column}"
                    );
                }
            }
        }
        (Err(actual), Err(expected)) => assert_eq!(actual, expected),
        _ => panic!("different singularity result for survivors {valid:?}"),
    }
}

#[test]
fn wide_sparse_inverse_matches_dense_reference_at_storage_boundaries() {
    fn check<F: Field>() {
        for data in [63, 64, 65, 128, 240] {
            let codec = crate::ReedSolomon::<F>::with_options(
                data,
                8,
                CodecOptions::builder()
                    .matrix_mode(MatrixMode::Cauchy)
                    .build(),
            )
            .unwrap();
            for count in [0, 1, 2, 4, 5] {
                for at_end in [false, true] {
                    let start = if at_end { data - count } else { 0 };
                    let missing = start..start + count;
                    let valid: Vec<_> = (0..data + 8)
                        .filter(|index| !missing.contains(index))
                        .take(data)
                        .collect();
                    let inverse = codec.build_data_decode_matrix(&valid).unwrap();
                    assert_eq!(
                        matches!(inverse, DecodeMatrix::Compact(_)),
                        data >= 64 && (1..=4).contains(&count),
                        "data={data} missing={count} at_end={at_end}"
                    );
                    for index in missing {
                        let row = inverse.missing_row(index);
                        assert_eq!(row.len(), data);
                        for (column, &value) in row.iter().enumerate() {
                            assert_eq!(value, inverse.get(index, column));
                        }
                    }
                    matches_full_inverse(&codec, &valid);
                }
            }
        }
    }
    check::<galois_8::Field>();
    check::<galois_16::Field>();
}

#[test]
fn compact_custom_inverse_keeps_singularity_and_nonadjacent_unit_columns() {
    fn check<F: Field>() {
        let data = 64;
        let codec = crate::ReedSolomon::<F>::with_custom_matrix(
            data,
            4,
            &vec![vec![F::one(); data]; 4],
            CodecOptions::default(),
        )
        .unwrap();
        for missing in [vec![0], vec![31], vec![63], vec![0, 63], vec![11, 32, 63]] {
            let valid: Vec<_> = (0..68)
                .filter(|index| !missing.contains(index))
                .take(data)
                .collect();
            matches_full_inverse(&codec, &valid);
        }

        let codec = crate::ReedSolomon::<F>::with_options(
            data,
            8,
            CodecOptions::builder()
                .matrix_mode(MatrixMode::Cauchy)
                .build(),
        )
        .unwrap();
        let missing = [1, 17, 32, 62];
        let valid: Vec<_> = (0..72)
            .filter(|index| !missing.contains(index))
            .take(data)
            .collect();
        matches_full_inverse(&codec, &valid);
    }
    check::<galois_8::Field>();
    check::<galois_16::Field>();
}

#[test]
fn compact_cached_inverse_shares_only_equivalent_selected_survivors() {
    let codec = galois_8::ReedSolomon::new(64, 8).unwrap();
    let valid: Vec<_> = (1..=64).collect();
    let first = codec.get_data_decode_matrix(&valid, &[0]).unwrap();
    assert!(matches!(first, DecodeMatrix::Compact(_)));
    let trailing = codec.get_data_decode_matrix(&valid, &[0, 67, 69]).unwrap();
    assert!(first.ptr_eq(&trailing));
    let second_inputs: Vec<_> = (1..64).chain([65]).collect();
    let second = codec
        .get_data_decode_matrix(&second_inputs, &[0, 64])
        .unwrap();
    assert!(!first.ptr_eq(&second));
    matches_full_inverse(&codec, &second_inputs);
}

fn all_small_survivors<F: Field>() {
    for mode in [
        MatrixMode::Vandermonde,
        MatrixMode::Cauchy,
        MatrixMode::JerasureLike,
    ] {
        let codec = crate::ReedSolomon::<F>::with_options(
            4,
            4,
            CodecOptions::builder()
                .matrix_mode(mode)
                .inversion_cache(false)
                .build(),
        )
        .unwrap();
        for mask in 0u16..256 {
            if mask.count_ones() < 4 {
                continue;
            }
            let valid: Vec<_> = (0..8).filter(|&i| mask & (1 << i) != 0).take(4).collect();
            matches_full_inverse(&codec, &valid);
        }
    }
}

#[test]
fn systematic_decode_matches_full_inverse_for_all_small_gf8_survivors() {
    all_small_survivors::<galois_8::Field>();
}

#[test]
fn systematic_decode_matches_full_inverse_for_all_small_gf16_survivors() {
    all_small_survivors::<galois_16::Field>();
}

#[test]
fn systematic_decode_matches_full_inverse_across_large_erasure_blocks() {
    fn check<F: Field>() {
        for mode in [MatrixMode::Vandermonde, MatrixMode::Cauchy] {
            let codec = crate::ReedSolomon::<F>::with_options(
                32,
                16,
                CodecOptions::builder()
                    .matrix_mode(mode)
                    .inversion_cache(false)
                    .build(),
            )
            .unwrap();
            for count in 1..=16 {
                for start in [0, 7, 16] {
                    let valid: Vec<_> = (0..48)
                        .filter(|&i| !(start..start + count).contains(&i))
                        .take(32)
                        .collect();
                    matches_full_inverse(&codec, &valid);
                }
            }
        }
    }
    check::<galois_8::Field>();
    check::<galois_16::Field>();
}

#[test]
fn custom_decode_retains_pivot_swaps_and_singular_errors() {
    let codec = galois_8::ReedSolomon::with_custom_matrix(
        4,
        4,
        &[
            vec![0, 1, 3, 5],
            vec![1, 0, 7, 9],
            vec![1, 0, 7, 9],
            vec![0, 0, 0, 0],
        ],
        CodecOptions::builder().inversion_cache(false).build(),
    )
    .unwrap();
    for mask in 0u16..256 {
        if mask.count_ones() != 4 {
            continue;
        }
        let valid: Vec<_> = (0..8).filter(|&i| mask & (1 << i) != 0).collect();
        matches_full_inverse(&codec, &valid);
    }
    let mut shards = vec![
        None,
        Some(vec![1; 33]),
        Some(vec![2; 33]),
        Some(vec![3; 33]),
        None,
        None,
        None,
        Some(vec![0; 33]),
    ];
    let before = shards.clone();
    assert_eq!(
        codec.reconstruct(&mut shards),
        Err(Error::InvalidCustomMatrix)
    );
    assert_eq!(
        shards, before,
        "singular recovery must not publish a destination"
    );
    // Two known data rows and two identical parity equations: the reduced
    // 2x2 system is singular. No missing data or parity may be initialized.
    let mut shards = vec![
        None,
        None,
        Some(vec![1; 33]),
        Some(vec![2; 33]),
        None,
        Some(vec![3; 33]),
        Some(vec![4; 33]),
        None,
    ];
    let before = shards.clone();
    assert_eq!(
        codec.reconstruct(&mut shards),
        Err(Error::InvalidCustomMatrix)
    );
    assert_eq!(shards, before, "reduced singular solve must not publish");
}

#[test]
fn single_data_gf16_decode_retains_general_tower_coefficients() {
    for mode in [MatrixMode::Vandermonde, MatrixMode::Cauchy] {
        let codec = galois_16::ReedSolomon::with_options(
            2,
            255,
            CodecOptions::builder()
                .matrix_mode(mode)
                .inversion_cache(false)
                .build(),
        )
        .unwrap();
        for valid in [[0, 256], [1, 256], [255, 256]] {
            matches_full_inverse(&codec, &valid);
        }
    }
}

#[test]
fn systematic_decode_retains_general_tower_pivot_swaps_and_singular_errors() {
    let codec = galois_16::ReedSolomon::with_custom_matrix(
        4,
        4,
        &[
            vec![[0, 0], [0, 1], [1, 3], [2, 5]],
            vec![[0, 1], [0, 0], [3, 7], [4, 9]],
            vec![[0, 1], [0, 0], [3, 7], [4, 9]],
            vec![[0, 0]; 4],
        ],
        CodecOptions::builder().inversion_cache(false).build(),
    )
    .unwrap();
    for mask in 0u16..256 {
        if mask.count_ones() == 4 {
            let valid: Vec<_> = (0..8).filter(|&i| mask & (1 << i) != 0).collect();
            matches_full_inverse(&codec, &valid);
        }
    }
}

#[cfg(feature = "std")]
mod reduced_work {
    use super::*;
    use std::cell::Cell;

    std::thread_local! {
        static PRODUCTS: Cell<usize> = const { Cell::new(0) };
    }

    struct CountedField<const BYTE_ROWS: bool>;
    impl<const BYTE_ROWS: bool> Field for CountedField<BYTE_ROWS> {
        const ORDER: usize = 256;
        type Elem = u8;
        fn as_gf8_slice(input: &[u8]) -> Option<&[u8]> {
            BYTE_ROWS.then_some(input)
        }
        fn as_gf8_slice_mut(input: &mut [u8]) -> Option<&mut [u8]> {
            BYTE_ROWS.then_some(input)
        }
        fn add(a: u8, b: u8) -> u8 {
            galois_8::add(a, b)
        }
        fn mul(a: u8, b: u8) -> u8 {
            PRODUCTS.with(|count| count.set(count.get() + 1));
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
        fn mul_slice_add(scale: u8, input: &[u8], output: &mut [u8]) {
            PRODUCTS.with(|count| count.set(count.get() + input.len()));
            <galois_8::Field as Field>::mul_slice_add(scale, input, output);
        }
    }

    #[test]
    fn two_missing_data_eliminates_only_unknown_equations() {
        fn check<const BYTE_ROWS: bool>() {
            for start in [0, 7, 16, 30] {
                let codec = crate::ReedSolomon::<CountedField<BYTE_ROWS>>::new(32, 16).unwrap();
                let valid: Vec<_> = (0..48)
                    .filter(|&index| !(start..start + 2).contains(&index))
                    .take(32)
                    .collect();
                PRODUCTS.with(|count| count.set(0));
                let actual = codec.build_data_decode_matrix(&valid).unwrap();
                let products = PRODUCTS.with(Cell::get);
                // A 2-row solve, independent of where the missing data lie.
                // Count vector element products too; a SIMD call cannot hide
                // elimination of the 30 known systematic equations.
                assert!(products <= 4 * 2 * 2 * (32 + 2), "{products} products");
                let reference = galois_8::ReedSolomon::new(32, 16).unwrap();
                let mut selected = crate::matrix::Matrix::<CountedField<BYTE_ROWS>>::new(32, 32);
                for (row, &index) in valid.iter().enumerate() {
                    for column in 0..32 {
                        selected.set(
                            row,
                            column,
                            reference.encoding_format().matrix().get(index, column),
                        );
                    }
                }
                PRODUCTS.with(|count| count.set(0));
                let expected = selected.invert().unwrap();
                let dense_products = PRODUCTS.with(Cell::get);
                assert!(products < dense_products);
                println!(
                    "systematic decode byte_rows={BYTE_ROWS} missing_start={start} products={products} dense_products={dense_products}"
                );
                for row in 0..32 {
                    for column in 0..32 {
                        assert_eq!(actual.get(row, column), expected.get(row, column));
                    }
                }
            }
        }
        check::<false>();
        check::<true>();
    }
}

fn cache_by_selected_survivors<F: Field>() {
    use alloc::collections::BTreeMap;
    for mode in [
        MatrixMode::Vandermonde,
        MatrixMode::Cauchy,
        MatrixMode::JerasureLike,
    ] {
        let codec = crate::ReedSolomon::<F>::with_options(
            4,
            4,
            CodecOptions::builder()
                .matrix_mode(mode)
                .inversion_cache_capacity(256)
                .build(),
        )
        .unwrap();
        let mut by_inputs = BTreeMap::<Vec<usize>, DecodeMatrix<F>>::new();
        let mut patterns = 0;
        for mask in 0u16..256 {
            if mask.count_ones() < 4 {
                continue;
            }
            patterns += 1;
            let valid: Vec<_> = (0..8).filter(|&i| mask & (1 << i) != 0).take(4).collect();
            let invalid: Vec<_> = (0..8).filter(|&i| mask & (1 << i) == 0).collect();
            let mut selected = crate::matrix::Matrix::<F>::new(4, 4);
            for (row, &input) in valid.iter().enumerate() {
                for column in 0..4 {
                    selected.set(
                        row,
                        column,
                        codec.encoding_format().matrix().get(input, column),
                    );
                }
            }
            // Full elimination and complete selected-input keys are independent
            // oracles for the production cache's shortened erasure-prefix key.
            match (
                codec.get_data_decode_matrix(&valid, &invalid),
                selected.invert(),
            ) {
                (Ok(actual), Ok(expected)) => {
                    for row in 0..4 {
                        for column in 0..4 {
                            assert_eq!(actual.get(row, column), expected.get(row, column));
                        }
                    }
                    if let Some(previous) = by_inputs.get(&valid) {
                        assert!(previous.ptr_eq(&actual), "same inputs rebuilt: {valid:?}");
                    } else {
                        assert!(by_inputs.values().all(|previous| !previous.ptr_eq(&actual)));
                        by_inputs.insert(valid, actual);
                    }
                }
                (Err(actual), Err(_)) => assert_eq!(actual, Error::InvalidCustomMatrix),
                _ => panic!("cache changed singularity for {mode:?}, {valid:?}, {invalid:?}"),
            }
        }
        assert_eq!(patterns, 163);
        assert!(!by_inputs.is_empty());
        #[cfg(feature = "std")]
        eprintln!(
            "INVERSE_CACHE_SELECTED_INPUT_ORACLE field_order={} matrix={mode:?} patterns={patterns}",
            F::ORDER
        );
    }
}

#[test]
fn gf8_inverse_cache_ignores_only_unselected_trailing_erasures() {
    cache_by_selected_survivors::<galois_8::Field>();
}

#[test]
fn gf16_inverse_cache_ignores_only_unselected_trailing_erasures() {
    cache_by_selected_survivors::<galois_16::Field>();
}

#[test]
fn cached_survivors_do_not_hide_a_singular_custom_replacement() {
    let codec = galois_8::ReedSolomon::with_custom_matrix(
        4,
        4,
        &[
            vec![1, 1, 3, 5],
            vec![0, 1, 7, 9],
            vec![1, 0, 7, 9],
            vec![0, 0, 0, 0],
        ],
        CodecOptions::default(),
    )
    .unwrap();
    let warm = codec.get_data_decode_matrix(&[1, 2, 3, 4], &[0]).unwrap();
    for missing in [&[0, 4][..], &[0, 4, 6], &[0, 4, 6, 7]] {
        assert!(matches!(
            codec.get_data_decode_matrix(&[1, 2, 3, 5], missing),
            Err(Error::InvalidCustomMatrix)
        ));
    }
    let repeated = codec
        .get_data_decode_matrix(&[1, 2, 3, 4], &[0, 5, 6, 7])
        .unwrap();
    assert!(warm.ptr_eq(&repeated));
    let uncached = galois_8::ReedSolomon::with_options(
        4,
        4,
        CodecOptions::builder().inversion_cache(false).build(),
    )
    .unwrap();
    let first = uncached
        .get_data_decode_matrix(&[1, 2, 3, 4], &[0])
        .unwrap();
    let second = uncached
        .get_data_decode_matrix(&[1, 2, 3, 4], &[0, 5])
        .unwrap();
    assert!(!first.ptr_eq(&second));
}

#[test]
fn recovered_input_merge_matches_systematic_order_for_every_small_erasure_mask() {
    fn check<F: Field>() {
        for data in 1..=9 {
            let shards: Vec<_> = (0..data * 2).map(|i| [F::nth(i)]).collect();
            for mask in 0usize..1 << data {
                let targets: Vec<_> = (0..data).filter(|i| mask & (1 << i) != 0).collect();
                let recovered: Vec<_> = targets.iter().map(|&i| shards[i].as_slice()).collect();
                let mut inputs: Vec<_> = (0..data)
                    .filter(|i| mask & (1 << i) == 0)
                    .chain(data..data + targets.len())
                    .map(|i| shards[i].as_slice())
                    .collect();
                let pointer = inputs.as_ptr();
                let capacity = inputs.capacity();
                ReedSolomon::<F>::use_recovered_data(&mut inputs, &targets, &recovered);
                assert_eq!(inputs.as_ptr(), pointer);
                assert_eq!(inputs.capacity(), capacity);
                for (input, original) in inputs.iter().zip(&shards[..data]) {
                    assert!(
                        core::ptr::eq(*input, original.as_slice()),
                        "data={data} mask={mask}"
                    );
                }
            }
        }
    }
    check::<galois_8::Field>();
    check::<galois_16::Field>();
}

#[cfg(all(feature = "std", panic = "unwind"))]
#[test]
fn packed_leopard_staging_preserves_errors_reborrows_and_publication_order() {
    let codec = galois_8::ReedSolomon::with_options(
        16,
        8,
        CodecOptions::builder()
            .codec_family(crate::CodecFamily::LeopardGF8)
            .build(),
    )
    .unwrap();
    let make_slots = || {
        let mut slots = vec![crate::ShardSlot::new_present(vec![7; 128]); 24];
        slots[0] = crate::ShardSlot::new_missing(vec![0xa5; 128]);
        slots[3] = crate::ShardSlot::new_missing(vec![0x5a; 128]);
        slots[16] = crate::ShardSlot::new_missing(vec![0x3c; 128]);
        slots
    };
    let mut slots = make_slots();
    let before = slots.clone();
    let result = codec.reconstruct_leopard_impl(
        &mut slots,
        |i| i != 3,
        |_, outputs, _, _, _| {
            assert_eq!(
                outputs.iter().map(|(index, _)| *index).collect::<Vec<_>>(),
                [0, 16]
            );
            outputs[0].1.fill(0x11);
            outputs[1].1.fill(0x22);
            Err(Error::IncorrectShardSize)
        },
    );
    assert_eq!(result, Err(Error::IncorrectShardSize));
    assert_eq!(slots, before);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = codec.reconstruct_leopard_impl(
            &mut slots,
            |i| i != 3,
            |_, outputs, _, _, _| {
                outputs[0].1.fill(0x11);
                outputs[1].1.fill(0x22);
                panic!("injected decoder panic");
            },
        );
    }));
    assert!(result.is_err());
    assert_eq!(slots, before);

    codec
        .reconstruct_leopard_impl(
            &mut slots,
            |i| i != 3,
            |_, outputs, _, _, _| {
                outputs[0].1.fill(0x31);
                outputs[1].1.fill(0x42);
                outputs[0].1 = &mut [];
                Ok(())
            },
        )
        .unwrap();
    assert!(slots[0].is_present() && slots[16].is_present());
    assert_eq!(slots[0].as_inner(), &vec![0x31; 128]);
    assert_eq!(slots[16].as_inner(), &vec![0x42; 128]);
    assert!(!slots[3].is_present());
    assert_eq!(slots[3].as_inner(), &vec![0x5a; 128]);

    let mut slots = make_slots();
    slots[3] = crate::ShardSlot::new_missing(vec![0x5a; 127]);
    let result = codec.reconstruct_leopard_impl(
        &mut slots,
        |i| i != 16,
        |_, outputs, _, _, _| {
            outputs[0].1.fill(0x31);
            outputs[1].1.fill(0x42);
            Ok(())
        },
    );
    assert_eq!(result, Err(Error::IncorrectShardSize));
    assert!(slots[0].is_present());
    assert_eq!(slots[0].as_inner(), &vec![0x31; 128]);
    assert!(!slots[3].is_present() && !slots[16].is_present());
}

#[cfg(feature = "std")]
#[test]
fn packed_leopard_staging_handles_shards_that_change_state_during_binding() {
    struct ChangingShard {
        bytes: Vec<u8>,
        initially_present: bool,
        present_at_binding: bool,
        reads: usize,
        published: bool,
    }
    impl ReconstructShard<galois_8::Field> for ChangingShard {
        fn len(&self) -> Option<usize> {
            self.initially_present.then_some(self.bytes.len())
        }
        fn get(&mut self) -> Option<&mut [u8]> {
            self.reads += 1;
            let present = if self.reads == 1 {
                self.initially_present
            } else {
                self.present_at_binding
            };
            present.then_some(self.bytes.as_mut_slice())
        }
        fn get_or_initialize(
            &mut self,
            len: usize,
        ) -> crate::ReconstructInitResult<'_, galois_8::Field> {
            if self.bytes.len() != len {
                return Err(Err(Error::IncorrectShardSize));
            }
            self.published = true;
            Err(Ok(self.bytes.as_mut_slice()))
        }
    }
    let codec = galois_8::ReedSolomon::with_options(
        4,
        2,
        CodecOptions::builder()
            .codec_family(crate::CodecFamily::LeopardGF8)
            .build(),
    )
    .unwrap();
    let mut slots: Vec<_> = (0..6)
        .map(|i| ChangingShard {
            bytes: vec![0xa5; 512],
            initially_present: i < 4,
            present_at_binding: i == 3,
            reads: 0,
            published: false,
        })
        .collect();
    codec
        .reconstruct_leopard_impl(
            &mut slots,
            |_| true,
            |present, outputs, _, _, _| {
                assert_eq!(present, &[false, false, false, true, false, false]);
                assert_eq!(
                    outputs.iter().map(|(index, _)| *index).collect::<Vec<_>>(),
                    [0, 1, 2, 4, 5]
                );
                for (index, output) in outputs {
                    assert_eq!(output.len(), 512);
                    output.fill(*index as u8);
                }
                Ok(())
            },
        )
        .unwrap();
    for (index, shard) in slots.iter().enumerate() {
        if index == 3 {
            assert!(!shard.published);
            assert_eq!(shard.bytes, vec![0xa5; 512]);
        } else {
            assert!(shard.published);
            assert_eq!(shard.bytes, vec![index as u8; 512]);
        }
    }

    // Eight newly missing shards exceed both the two inline buffers and the
    // inline capacity of the overflow metadata. A custom decoder still sees
    // all requested outputs and publication keeps their order.
    let codec = galois_8::ReedSolomon::with_options(
        6,
        2,
        CodecOptions::builder()
            .codec_family(crate::CodecFamily::LeopardGF8)
            .build(),
    )
    .unwrap();
    let mut slots: Vec<_> = (0..8)
        .map(|i| ChangingShard {
            bytes: vec![0xa5; 1024],
            initially_present: i < 6,
            present_at_binding: false,
            reads: 0,
            published: false,
        })
        .collect();
    codec
        .reconstruct_leopard_impl(
            &mut slots,
            |_| true,
            |present, outputs, _, _, _| {
                assert!(present.iter().all(|value| !value));
                for (index, output) in outputs {
                    assert_eq!(output.len(), 1024);
                    output.fill(*index as u8);
                }
                Ok(())
            },
        )
        .unwrap();
    for (index, shard) in slots.iter().enumerate() {
        assert!(shard.published);
        assert_eq!(shard.bytes, vec![index as u8; 1024]);
    }
}

#[test]
fn leopard_compact_outputs_reject_duplicate_or_present_shard_indices() {
    let present = [true, true, false, false];
    let bytes = [0; 64];
    let inputs = [Some(bytes.as_slice()), Some(bytes.as_slice()), None, None];
    let mut a = [0; 64];
    let mut b = [0; 64];
    for indices in [[2, 2], [3, 2], [0, 3], [2, 4]] {
        let outputs = [
            (indices[0], a.as_mut_slice()),
            (indices[1], b.as_mut_slice()),
        ];
        assert_eq!(
            validate_leopard_decode_buffers(&present, &outputs, &inputs, 2, 2),
            Err(Error::InvalidShardFlags)
        );
    }
    let outputs = [(2, a.as_mut_slice()), (3, b.as_mut_slice())];
    assert_eq!(
        validate_leopard_decode_buffers(&present, &outputs, &inputs, 2, 2),
        Ok(64)
    );
}

#[cfg(feature = "std")]
#[test]
fn reused_leopard_staging_is_zeroed_and_nested_leases_own_distinct_buffers() {
    LEOPARD_STAGING_CACHE.with(|cache| cache.set(Vec::new()));
    let mut outer = LeopardStaging::new(128);
    outer.0.fill(0xaa);
    let mut nested = LeopardStaging::new(256);
    let cached = nested.0.as_ptr();
    assert_ne!(outer.0.as_ptr(), cached);
    nested.0.fill(0xbb);
    assert_eq!(outer.0, [0xaa; 128]);
    drop(nested);
    drop(outer);

    drop(LeopardStaging::new(LEOPARD_STAGING_CACHE_BYTES + 64));
    let staging = LeopardStaging::new(192);
    assert_eq!(staging.0.as_ptr(), cached);
    assert_eq!(staging.0, [0; 192]);
}
