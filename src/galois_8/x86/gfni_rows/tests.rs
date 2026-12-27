use super::*;
extern crate alloc;
use alloc::{vec, vec::Vec};

fn compare(
    kernel: SelectedRowKernel,
    n: usize,
    p: usize,
    len: usize,
    shifted: bool,
    chunk: usize,
    sparse_seed: Option<u8>,
) {
    let input_start = usize::from(shifted);
    let output_start = if shifted { 3 } else { 0 };
    let data: Vec<Vec<u8>> = (0..n)
        .map(|j| {
            (0..len + input_start + 5)
                .map(|i| (j * 73 + i * 109 + i / 13 + 17) as u8)
                .collect()
        })
        .collect();
    let inputs: Vec<&[u8]> = data
        .iter()
        .map(|v| &v[input_start..input_start + len])
        .collect();
    let rows: Vec<Vec<u8>> = (0..p)
        .map(|j| {
            (0..n)
                .map(|i| match sparse_seed {
                    None => (2 + (j * 37 + i * 53) % 254) as u8,
                    Some(seed) => match (i + j) % 4 {
                        0 => 0,
                        1 => 1,
                        _ => seed.wrapping_add((i * 37 + j * 19) as u8),
                    },
                })
                .collect()
        })
        .collect();
    let row_refs: Vec<&[u8]> = rows.iter().map(Vec::as_slice).collect();
    let mut output = vec![vec![0xa5; len + output_start + 7]; p];
    let mut expected = output.clone();
    for (row, out) in rows.iter().zip(&mut expected) {
        for index in 0..len {
            out[output_start + index] = row.iter().zip(&inputs).fold(0, |sum, (&c, data)| {
                sum ^ super::super::super::mul(c, data[index])
            });
        }
    }
    let mut views: Vec<&mut [u8]> = output
        .iter_mut()
        .map(|v| &mut v[output_start..output_start + len])
        .collect();
    kernel
        .execute(&row_refs, &inputs, &mut views, len, chunk)
        .unwrap();
    assert_eq!(
        output, expected,
        "inputs={n}, outputs={p}, len={len}, chunk={chunk}, shifted={shifted}"
    );
}

#[test]
fn row_selection_never_substitutes_another_arithmetic_backend() {
    for backend in [
        BackendId::ScalarRust,
        BackendId::RustAvx2,
        BackendId::RustAvx512,
        BackendId::RustSsse3,
        BackendId::RustNeon,
        BackendId::RustVsx,
    ] {
        assert!(SelectedRowKernel::from_backend(backend).is_none());
    }
    assert_eq!(
        SelectedRowKernel::from_backend(BackendId::RustGfniAvx2)
            .unwrap()
            .width,
        32
    );
    assert_eq!(
        SelectedRowKernel::from_backend(BackendId::RustGfniAvx512)
            .unwrap()
            .width,
        64
    );
}

#[cfg(feature = "std")]
#[test]
fn native_gfni_rows_match_scalar_across_coefficients_groups_offsets_and_tails() {
    let avx2 = std::is_x86_feature_detected!("gfni") && std::is_x86_feature_detected!("avx2");
    let avx512 = std::is_x86_feature_detected!("gfni")
        && std::is_x86_feature_detected!("avx512f")
        && std::is_x86_feature_detected!("avx512bw");
    for (supported, backend) in [
        (avx2, BackendId::RustGfniAvx2),
        (avx512, BackendId::RustGfniAvx512),
    ] {
        if !supported {
            continue;
        }
        let kernel = SelectedRowKernel::from_backend(backend).unwrap();
        // The same full-width AVX2 shard can be split by a smaller job.
        // Exercise both sides of the whole-shard dispatch with guard bytes.
        for len in [224, 225, 255, 256, 257] {
            for chunk in [127, len - 1, len, len + 1] {
                compare(kernel, 8, 3, len, true, chunk, None);
                compare(kernel, 10, 4, len, true, chunk, Some(0x9a));
            }
        }
        for len in 1..=64 {
            compare(kernel, 10, 4, len, true, len, Some(0x9a));
            compare(kernel, 4, 2, len, true, len, None);
        }
        // Cover every paired batch remainder at a nonzero, unaligned
        // offset followed by a short final chunk.
        for chunk in 127..=12 * kernel.width {
            compare(kernel, 10, 4, 2 * chunk + 127, true, chunk, None);
        }
        // Three outputs always use the single-row kernel. Exercise every
        // short-vector count, each possible overlap and the first longer row.
        for chunk in kernel.width..=8 * kernel.width + 1 {
            compare(kernel, 8, 3, 2 * chunk + 7, true, chunk, None);
            compare(kernel, 8, 3, chunk, true, chunk, None);
            compare(kernel, 8, 3, chunk, true, chunk, Some(0x9a));
        }
        // Exercise paired dense rows, an unaligned full chunk and a short
        // final chunk. Keep guard bytes on both sides of every destination.
        for n in [4, 10, 32] {
            for p in [2, 3, 4] {
                for len in [
                    255, 256, 257, 511, 512, 513, 4095, 4096, 4097, 8191, 8192, 8193, 16449,
                ] {
                    compare(kernel, n, p, len, true, 8191, None);
                }
            }
        }
        for tail in 0..kernel.width {
            // Exercise both a short final chunk and a partial vector following
            // a full four-vector batch, with unaligned input and output views.
            let chunk = 4 * kernel.width + tail;
            compare(kernel, 10, 4, chunk * 2 + tail, true, chunk, Some(0x9a));
        }
        for n in [4, 5, 8, 10, 31, 32] {
            for p in [1, 4] {
                for len in [
                    0, 1, 31, 32, 33, 63, 64, 65, 255, 1023, 1024, 1025, 4096, 4097,
                ] {
                    for shifted in [false, true] {
                        for chunk in [97, 4096] {
                            compare(kernel, n, p, len, shifted, chunk, Some(0x9a));
                        }
                    }
                }
            }
        }
        for c in 0..=u8::MAX {
            compare(kernel, 4, 1, 257, true, 64, Some(c));
        }
        // Fill the complete 32-term plan with general coefficients, alongside
        // its all-zero and all-unit rows. 257 bytes spans a complete batch and
        // a one-byte remainder at both native vector widths.
        let dense_data: Vec<Vec<u8>> = (0..32)
            .map(|j| {
                (0..257)
                    .map(|i| (j * 73 + i * 109 + j * i * 17) as u8)
                    .collect()
            })
            .collect();
        let dense_inputs: Vec<&[u8]> = dense_data.iter().map(Vec::as_slice).collect();
        let dense_rows = [
            vec![0; 32],
            vec![1; 32],
            (0..32).map(|i| 2 + (i * 13 % 254) as u8).collect(),
            vec![0x9a; 32],
        ];
        let dense_refs: Vec<&[u8]> = dense_rows.iter().map(Vec::as_slice).collect();
        let expected: Vec<Vec<u8>> = dense_rows
            .iter()
            .map(|row| {
                (0..257)
                    .map(|at| {
                        row.iter().zip(&dense_inputs).fold(0, |sum, (&c, input)| {
                            sum ^ super::super::super::mul(c, input[at])
                        })
                    })
                    .collect()
            })
            .collect();
        let mut dense_output = vec![vec![0xa5; 257]; 4];
        let mut dense_views: Vec<&mut [u8]> =
            dense_output.iter_mut().map(Vec::as_mut_slice).collect();
        kernel
            .execute(&dense_refs, &dense_inputs, &mut dense_views, 257, 4096)
            .unwrap();
        assert_eq!(dense_output, expected);

        let data = [[3u8; 65], [5; 65], [7; 65], [11; 65]];
        let inputs = data.each_ref().map(|v| v.as_slice());
        let rows = [[0u8; 4], [1; 4], [0, 1, 0, 0], [0, 0, 0, 0x9a]];
        let row_refs = rows.each_ref().map(|v| v.as_slice());
        let mut output = vec![vec![0xa5; 65]; 4];
        let mut views: Vec<&mut [u8]> = output.iter_mut().map(Vec::as_mut_slice).collect();
        kernel
            .execute(&row_refs, &inputs, &mut views, 65, 64)
            .unwrap();
        assert_eq!(
            output,
            vec![
                vec![0; 65],
                vec![3 ^ 5 ^ 7 ^ 11; 65],
                vec![5; 65],
                vec![super::super::super::mul(0x9a, 11); 65]
            ]
        );
    }
    if avx2 || avx512 {
        eprintln!("GFNI row kernels executed: avx2={avx2} avx512={avx512}");
    }
}

#[cfg(all(any(rse_x86_avx2, rse_x86_avx512), feature = "std"))]
#[test]
fn short_recovery_checks_the_last_survivor_before_storing() {
    use crate::galois_8::x86::try_recover_short;
    use crate::galois_8::{Field, mul};
    if !matches!(
        active_backend_id(),
        BackendId::RustGfniAvx2 | BackendId::RustGfniAvx512
    ) {
        return;
    }
    let data = core::array::from_fn::<_, 10, _>(|i| {
        core::array::from_fn::<_, 257, _>(|j| (i * 17 + j * 73) as u8)
    });
    let row = [0, 1, 42, 255, 7, 91, 33, 216, 125, 173];
    for count in [4, 10] {
        let row = &row[..count];
        for len in 64..=256 {
            let mut views = data.each_ref().map(|s| &s[1..=len]);
            let inputs = &mut views[..count];
            let mut out = [0xa5; 258];
            inputs[count - 1] = &data[count - 1][1..len];
            assert!(try_recover_short::<Field>(row, inputs, &mut out[1..=len]).is_none());
            assert_eq!(out, [0xa5; 258]);
            inputs[count - 1] = &data[count - 1][1..=len];
            try_recover_short::<Field>(row, inputs, &mut out[1..=len]).unwrap();
            for i in 1..=len {
                let expected = row
                    .iter()
                    .zip(&data)
                    .fold(0, |sum, (&c, shard)| sum ^ mul(c, shard[i]));
                assert_eq!(out[i], expected, "len={len}, byte={i}");
            }
            assert_eq!(out[0], 0xa5);
            assert_eq!(out[len + 1], 0xa5);
        }
    }
}

#[test]
fn generic_four_two_rows_start_at_one_full_vector() {
    let avx512 = match active_backend_id() {
        BackendId::RustGfniAvx2 => false,
        BackendId::RustGfniAvx512 => true,
        _ => return,
    };
    for len in [32, 63, 64, 65, 127, 128, 192, 255, 256, 257] {
        let stream = avx512 && len < 64;
        assert_eq!(SelectedRowKernel::select(4, 2, len).is_none(), stream);
        assert!(SelectedRowKernel::select(4, 4, len).is_some());
        assert!(SelectedRowKernel::select(6, 2, len).is_some());
        assert!(SelectedRowKernel::select(10, 4, len).is_some());
    }
}

#[test]
fn dense_pairs_start_after_eight_vectors_in_each_chunk() {
    // Mark the bytes handled by each callback independently of the host ISA.
    let input = [0x3c; 1026];
    let inputs = [&input[..]; 4];
    let rows = [&[2; 4][..]; 2];
    for width in [32, 64] {
        let kernel = SelectedRowKernel {
            width,
            code: |_, _, dst, _| dst.fill(1),
            pair: |_, _, [a, b], _| {
                a.fill(2);
                b.fill(2);
            },
        };
        for chunk in [127, 128, 129, 254, 255, 256, 257, 511, 512, 513, 770] {
            let mut a = [0; 1026];
            let mut b = [0; 1026];
            kernel
                .execute(&rows, &inputs, &mut [&mut a, &mut b], input.len(), chunk)
                .unwrap();
            for part in a.chunks(chunk) {
                let marker = if part.len() > 8 * width { 2 } else { 1 };
                assert!(
                    part.iter().all(|&v| v == marker),
                    "width={width} chunk={chunk}"
                );
            }
            assert_eq!(a, b);
        }
    }
}

#[test]
fn row_execution_rejects_complete_invalid_views_before_any_write() {
    const PAIR_MIN_BYTES: usize = 8 * 32 + 1;
    // This mock callback has no ISA precondition and would visibly overwrite
    // the first output if validation happened incrementally.
    unsafe fn overwrite(_: &[u8], _: &[&[u8]], out: &mut [u8], _: usize) {
        out.fill(0);
    }
    let kernel = SelectedRowKernel {
        code: overwrite,
        pair: |_, _, _, _| panic!("invalid views dispatched"),
        width: 32,
    };
    // Valid versions of these views would enter the dense pair kernel.
    let input = [0x3c; PAIR_MIN_BYTES];
    let short = &input[..PAIR_MIN_BYTES - 1];
    let rows = [[2; 4]; 2];
    let rows: Vec<&[u8]> = rows.iter().map(|row| row.as_slice()).collect();
    for invalid in 0..7 {
        let mut rows = rows.clone();
        if invalid == 5 {
            rows[1] = &input[..3];
        }
        if invalid == 6 {
            rows.truncate(1);
        }
        let mut data = vec![&input[..]; 4];
        if invalid == 0 {
            data[3] = short;
        }
        if invalid == 1 {
            data.truncate(3);
        }
        if invalid == 2 {
            data.resize(33, &input);
        }
        let mut a = [0xa5; PAIR_MIN_BYTES];
        let mut b = [0xa5; PAIR_MIN_BYTES];
        let mut outputs = [
            &mut a[..],
            if invalid == 3 {
                &mut b[..PAIR_MIN_BYTES - 1]
            } else {
                &mut b[..]
            },
        ];
        assert!(
            kernel
                .execute(
                    &rows,
                    &data,
                    &mut outputs,
                    PAIR_MIN_BYTES,
                    if invalid == 4 { 0 } else { PAIR_MIN_BYTES }
                )
                .is_err()
        );
        assert_eq!(a, [0xa5; PAIR_MIN_BYTES]);
        assert_eq!(b, [0xa5; PAIR_MIN_BYTES]);
    }
}
