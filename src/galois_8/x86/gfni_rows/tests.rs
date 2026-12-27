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
        for len in 1..=64 {
            compare(kernel, 10, 4, len, true, len, Some(0x9a));
            compare(kernel, 4, 2, len, true, len, None);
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

#[test]
fn row_execution_rejects_complete_invalid_views_before_any_write() {
    // This mock callback has no ISA precondition and would visibly overwrite
    // the first output if validation happened incrementally.
    unsafe fn overwrite(_: &[u8], _: &[&[u8]], out: &mut [u8], _: usize) {
        out.fill(0);
    }
    let kernel = SelectedRowKernel {
        code: overwrite,
        pair: |_, _, _, _| panic!("invalid views dispatched"),
        width: 1,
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
