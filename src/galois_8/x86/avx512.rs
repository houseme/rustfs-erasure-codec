#[cfg(test)]
extern crate alloc;

/// A 64-byte recovery row fits in one register. Borrow only the stable
/// survivor slices supplied by reconstruction. Reject incompatible field
/// views before the sole store so the caller can use its ordinary fallback.
pub(crate) fn try_recover_vector<F: crate::Field>(
    row: &[F::Elem],
    inputs: &[&[F::Elem]],
    output: &mut [F::Elem],
) -> bool {
    if super::super::active_backend_id() != super::super::BackendId::RustAvx512 {
        return false;
    }
    // SAFETY: the active table backend requires both AVX-512F and AVX-512BW.
    unsafe { recover_vector::<F>(row, inputs, output).is_some() }
}

#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn recover_vector<F: crate::Field>(
    row: &[F::Elem],
    inputs: &[&[F::Elem]],
    output: &mut [F::Elem],
) -> Option<()> {
    use core::arch::x86_64::{
        _mm512_and_si512, _mm512_loadu_si512, _mm512_set1_epi8, _mm512_setzero_si512,
        _mm512_shuffle_epi8, _mm512_srli_epi64, _mm512_storeu_si512, _mm512_xor_si512,
    };
    let coefficients = F::as_gf8_slice(row)?;
    if coefficients.len() != inputs.len() {
        return None;
    }
    let mask = _mm512_set1_epi8(0x0f);
    let mut sum = _mm512_setzero_si512();
    for (&c, input) in coefficients.iter().zip(inputs) {
        let bytes: &[u8; 64] = F::as_gf8_slice(input)?.try_into().ok()?;
        let (low, high) = super::load_table_halves(c);
        // SAFETY: each table half has 16 bytes, and the checked input array
        // contains exactly one unaligned 64-byte vector.
        let (low, high) = unsafe { load_tables_avx512(low, high) };
        // SAFETY: the array length covers the full unaligned load.
        let x = unsafe { _mm512_loadu_si512(bytes.as_ptr().cast()) };
        let lo = _mm512_shuffle_epi8(low, _mm512_and_si512(x, mask));
        let hi = _mm512_shuffle_epi8(high, _mm512_and_si512(_mm512_srli_epi64::<4>(x), mask));
        sum = _mm512_xor_si512(sum, _mm512_xor_si512(lo, hi));
    }
    let dst: &mut [u8; 64] = F::as_gf8_slice_mut(output)?.try_into().ok()?;
    // SAFETY: the destination is an exclusive array of exactly 64 bytes.
    unsafe { _mm512_storeu_si512(dst.as_mut_ptr().cast(), sum) };
    Some(())
}

#[cfg(all(
    feature = "simd-avx512",
    target_arch = "x86_64",
    not(target_env = "msvc"),
    not(any(target_os = "android", target_os = "ios"))
))]
#[inline]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn load_tables_avx512(
    low: &[u8; 16],
    high: &[u8; 16],
) -> (core::arch::x86_64::__m512i, core::arch::x86_64::__m512i) {
    use core::arch::x86_64::{__m128i, _mm_loadu_si128, _mm512_broadcast_i32x4};

    // SAFETY: reads a 16-byte table half via an unaligned load; AVX512 is available in this `#[target_feature]` fn.
    let low128: __m128i = unsafe { _mm_loadu_si128(low.as_ptr().cast()) };
    // SAFETY: reads a 16-byte table half via an unaligned load; AVX512 is available in this `#[target_feature]` fn.
    let high128: __m128i = unsafe { _mm_loadu_si128(high.as_ptr().cast()) };

    (
        _mm512_broadcast_i32x4(low128),
        _mm512_broadcast_i32x4(high128),
    )
}

#[cfg(all(
    feature = "simd-avx512",
    target_arch = "x86_64",
    not(target_env = "msvc"),
    not(any(target_os = "android", target_os = "ios"))
))]
pub(crate) fn rust_avx512_mul_slice(c: u8, input: &[u8], out: &mut [u8]) {
    assert_eq!(input.len(), out.len());
    if input.is_empty() {
        return;
    }
    if c == 0 {
        out.fill(0);
        return;
    }
    if c == 1 {
        out.copy_from_slice(input);
        return;
    }
    // SAFETY: reached only after runtime `is_x86_feature_detected!` confirmed AVX512F and AVX512BW in the
    // dispatcher, satisfying the callee's `#[target_feature(enable = "avx512f,avx512bw")]` requirement.
    unsafe { rust_avx512_mul_impl::<false>(c, input, out) }
}

#[cfg(all(
    feature = "simd-avx512",
    target_arch = "x86_64",
    not(target_env = "msvc"),
    not(any(target_os = "android", target_os = "ios"))
))]
pub(crate) fn rust_avx512_mul_slice_xor(c: u8, input: &[u8], out: &mut [u8]) {
    assert_eq!(input.len(), out.len());
    if input.is_empty() {
        return;
    }
    if c == 0 {
        return;
    }
    if c == 1 {
        for (i, o) in input.iter().zip(out.iter_mut()) {
            *o ^= *i;
        }
        return;
    }
    // SAFETY: reached only after runtime `is_x86_feature_detected!` confirmed AVX512F and AVX512BW in the
    // dispatcher, satisfying the callee's `#[target_feature(enable = "avx512f,avx512bw")]` requirement.
    unsafe { rust_avx512_mul_impl::<true>(c, input, out) }
}

#[cfg(all(
    feature = "simd-avx512",
    target_arch = "x86_64",
    not(target_env = "msvc"),
    not(any(target_os = "android", target_os = "ios"))
))]
#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn rust_avx512_mul_impl<const XOR: bool>(c: u8, input: &[u8], out: &mut [u8]) {
    use core::arch::x86_64::{
        __m512i, _mm512_and_si512, _mm512_loadu_si512, _mm512_set1_epi8, _mm512_shuffle_epi8,
        _mm512_srli_epi64, _mm512_storeu_si512, _mm512_xor_si512,
    };

    let (low_half, high_half) = super::load_table_halves(c);
    // SAFETY: `low_half`/`high_half` are 16-byte table halves; broadcast to 512-bit.
    let (low_tbl, high_tbl): (__m512i, __m512i) =
        unsafe { load_tables_avx512(low_half, high_half) };
    let nibble_mask: __m512i = _mm512_set1_epi8(0x0f);

    let multiply = |input_vec| {
        let low = _mm512_and_si512(input_vec, nibble_mask);
        let high = _mm512_and_si512(_mm512_srli_epi64::<4>(input_vec), nibble_mask);
        _mm512_xor_si512(
            _mm512_shuffle_epi8(low_tbl, low),
            _mm512_shuffle_epi8(high_tbl, high),
        )
    };
    let (inputs, tail_input) = input.as_chunks::<64>();
    let (outputs, tail_out) = out.as_chunks_mut::<64>();
    for (input_chunk, out_chunk) in inputs.iter().zip(outputs) {
        // SAFETY: the unaligned load reads one complete 64-byte chunk.
        let product = multiply(unsafe { _mm512_loadu_si512(input_chunk.as_ptr().cast()) });
        if XOR {
            // SAFETY: `as_chunks_mut::<64>()` guarantees 64 valid bytes for load/store.
            let out_vec = unsafe { _mm512_loadu_si512(out_chunk.as_ptr().cast()) };
            // SAFETY: `as_chunks_mut::<64>()` guarantees 64 valid bytes for this unaligned store.
            unsafe {
                _mm512_storeu_si512(
                    out_chunk.as_mut_ptr().cast(),
                    _mm512_xor_si512(out_vec, product),
                )
            };
        } else {
            // SAFETY: `as_chunks_mut::<64>()` guarantees 64 valid bytes for the store.
            unsafe { _mm512_storeu_si512(out_chunk.as_mut_ptr().cast(), product) };
        }
    }

    // SAFETY: the dispatcher checked the ISA. Equal-length slices have equal
    // remainders of fewer than 64 bytes.
    unsafe { super::map_tail_avx512::<XOR>(c, tail_input, tail_out, multiply) };
}

#[cfg(all(
    test,
    feature = "simd-avx512",
    target_arch = "x86_64",
    not(target_env = "msvc"),
    not(any(target_os = "android", target_os = "ios")),
    feature = "std"
))]
mod tests {
    use alloc::vec;

    use super::*;
    #[cfg(feature = "simd-avx2")]
    use crate::galois_8::x86;
    use crate::galois_8::{mul_slice_scalar_for_test, mul_slice_xor_scalar_for_test};
    use crate::tests::fill_random;
    use rand;

    const LENGTHS: [usize; 8] = [0usize, 1, 63, 64, 65, 255, 1024, 10_003];

    #[test]
    fn avx512_matches_scalar_mul_slice() {
        if !(std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw"))
        {
            return;
        }
        for &len in &LENGTHS {
            for _ in 0..16 {
                let c = rand::random::<u8>();
                let mut input = vec![0; len];
                fill_random(&mut input);
                let mut scalar = vec![0; len];
                let mut avx512 = vec![0; len];

                mul_slice_scalar_for_test(c, &input, &mut scalar);
                rust_avx512_mul_slice(c, &input, &mut avx512);

                assert_eq!(scalar, avx512);
            }
        }
    }

    #[test]
    fn avx512_matches_scalar_mul_slice_xor() {
        if !(std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw"))
        {
            return;
        }
        for &len in &LENGTHS {
            for _ in 0..16 {
                let c = rand::random::<u8>();
                let mut input = vec![0; len];
                fill_random(&mut input);
                let mut scalar = vec![0; len];
                let mut avx512 = vec![0; len];
                fill_random(&mut scalar);
                avx512.copy_from_slice(&scalar);

                mul_slice_xor_scalar_for_test(c, &input, &mut scalar);
                rust_avx512_mul_slice_xor(c, &input, &mut avx512);

                assert_eq!(scalar, avx512);
            }
        }
    }

    #[cfg(feature = "simd-avx2")]
    #[test]
    fn avx512_matches_avx2_mul_slice() {
        if !(std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512bw"))
        {
            return;
        }
        for &len in &LENGTHS {
            for _ in 0..16 {
                let c = rand::random::<u8>();
                let mut input = vec![0; len];
                fill_random(&mut input);
                let mut avx2 = vec![0; len];
                let mut avx512 = vec![0; len];

                x86::avx2::rust_avx2_mul_slice(c, &input, &mut avx2);
                rust_avx512_mul_slice(c, &input, &mut avx512);

                assert_eq!(avx2, avx512);
            }
        }
    }
}
