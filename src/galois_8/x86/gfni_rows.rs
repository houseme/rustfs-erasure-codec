//! Checked GFNI dot products for bounded Classic coding rows.
use core::arch::x86_64::{
    _mm256_gf2p8affine_epi64_epi8, _mm256_loadu_si256, _mm256_set1_epi64x, _mm256_setzero_si256,
    _mm256_storeu_si256, _mm256_xor_si256, _mm512_gf2p8affine_epi64_epi8, _mm512_loadu_si512,
    _mm512_set1_epi64, _mm512_setzero_si512, _mm512_storeu_si512, _mm512_xor_si512,
};

use super::super::{BackendId, GFNI_MULTIPLY_MATRICES, active_backend_id};
use crate::Error;

type DotFn = unsafe fn(&[u8], &[&[u8]], &mut [u8], usize);
type PairFn = unsafe fn(&[&[u8]; 2], &[&[u8]], [&mut [u8]; 2], usize);

const PAIR_VECTORS: usize = 4;

/// The callback is private and selected only from the immutable GFNI backend.
#[derive(Clone, Copy)]
pub(crate) struct SelectedRowKernel {
    code: DotFn,
    pair: PairFn,
    width: usize,
}

impl SelectedRowKernel {
    fn from_backend(backend: BackendId) -> Option<Self> {
        match backend {
            BackendId::RustGfniAvx2 => Some(Self {
                code: dot_avx2,
                pair: pair_avx2,
                width: 32,
            }),
            BackendId::RustGfniAvx512 => Some(Self {
                code: dot_avx512,
                pair: pair_avx512,
                width: 64,
            }),
            _ => None,
        }
    }

    /// Short multi-output rows need one vector, or a masked AVX-512 load.
    /// Single-output rows keep coefficient streaming.
    pub(crate) fn select(inputs: usize, outputs: usize, shard_len: usize) -> Option<Self> {
        if !(4..=32).contains(&inputs) || !(2..=4).contains(&outputs) || shard_len == 0 {
            return None;
        }
        static SELECTED: spin::Once<Option<SelectedRowKernel>> = spin::Once::new();
        SELECTED
            .call_once(|| Self::from_backend(active_backend_id()))
            .filter(|kernel| match (kernel.width, inputs, outputs) {
                // For 4+2, streaming eight coefficients costs less than
                // preparing AVX-512 row views below a full paired batch.
                (64, 4, 2) => shard_len >= PAIR_VECTORS * kernel.width,
                (64, _, _) => true,
                _ => shard_len >= kernel.width,
            })
    }

    /// Check every view before the first output write. Chunk boundaries remain
    /// those chosen by the existing Classic scheduler.
    pub(crate) fn execute(
        self,
        rows: &[&[u8]],
        inputs: &[&[u8]],
        outputs: &mut [&mut [u8]],
        shard_len: usize,
        chunk_len: usize,
    ) -> Result<(), Error> {
        if inputs.len() < 4 {
            return Err(Error::TooFewDataShards);
        }
        if inputs.len() > 32 {
            return Err(Error::TooManyDataShards);
        }
        if outputs.is_empty() {
            return Err(Error::TooFewParityShards);
        }
        if outputs.len() > 4 {
            return Err(Error::TooManyParityShards);
        }
        if rows.len() != outputs.len() || rows.iter().any(|row| row.len() != inputs.len()) {
            return Err(Error::InvalidCustomMatrix);
        }
        if chunk_len == 0
            || inputs.iter().any(|v| v.len() != shard_len)
            || outputs.iter().any(|v| v.len() != shard_len)
        {
            return Err(Error::IncorrectShardSize);
        }
        // For a single vector, matrix lookup is cheaper than building a
        // per-row plan. Keep the mask in a register across all outputs.
        if self.width == 64 && (1..=64).contains(&shard_len) && chunk_len >= shard_len {
            // SAFETY: only the GFNI + AVX-512F/BW backend has width 64.
            // Counts, all coefficient rows and all lengths were checked above.
            unsafe { short_rows_avx512(rows, inputs, outputs, shard_len) };
            return Ok(());
        }
        // Keep sparse rows on the kernel that skips zeros and handles units
        // with XOR alone. A short last chunk still uses the original path.
        let pair_bytes = PAIR_VECTORS * self.width;
        let paired = shard_len.min(chunk_len) >= pair_bytes
            && rows.len().is_multiple_of(2)
            && rows.iter().all(|row| row.iter().all(|&c| c > 1));
        for start in (0..shard_len).step_by(chunk_len) {
            let end = start.saturating_add(chunk_len).min(shard_len);
            if paired && end - start >= pair_bytes {
                for (pair, [a, b]) in rows
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .zip(outputs.as_chunks_mut::<2>().0)
                {
                    // SAFETY: identical ISA and checked input bounds to the
                    // row kernel. Both disjoint outputs span a complete batch
                    // of the selected width (128 bytes on AVX2, 256 on AVX-512).
                    unsafe {
                        (self.pair)(
                            pair,
                            inputs,
                            [&mut a[start..end], &mut b[start..end]],
                            start,
                        )
                    };
                }
                continue;
            }
            for (row, output) in rows.iter().zip(outputs.iter_mut()) {
                // SAFETY: selection follows the detected immutable GFNI ISA;
                // all coefficient counts are 4..=32 and every input spans
                // start..end. The exclusive output chunk has exactly that
                // length. No view or dimension can change during execution.
                unsafe { (self.code)(row, inputs, &mut output[start..end], start) };
            }
        }
        Ok(())
    }
}

/// # Safety
/// The CPU supports GFNI and AVX-512F/BW. Each input and output spans
/// `len` bytes, with 1 <= len <= 64. Every row has one coefficient per input.
#[target_feature(enable = "gfni,avx512f,avx512bw")]
unsafe fn short_rows_avx512(
    rows: &[&[u8]],
    inputs: &[&[u8]],
    outputs: &mut [&mut [u8]],
    len: usize,
) {
    use core::arch::x86_64::{_mm512_mask_storeu_epi8, _mm512_maskz_loadu_epi8};
    let mask = u64::MAX >> (64 - len);
    for (row, output) in rows.iter().zip(outputs) {
        let mut sum = _mm512_setzero_si512();
        for (&coefficient, input) in row.iter().zip(inputs) {
            let matrix = _mm512_set1_epi64(GFNI_MULTIPLY_MATRICES[coefficient as usize]);
            // SAFETY: only the low len lanes access the validated input.
            let v = unsafe { _mm512_maskz_loadu_epi8(mask, input.as_ptr().cast()) };
            sum = _mm512_xor_si512(sum, _mm512_gf2p8affine_epi64_epi8::<0>(v, matrix));
        }
        // SAFETY: the same mask covers exactly the exclusive output slice.
        unsafe { _mm512_mask_storeu_epi8(output.as_mut_ptr().cast(), mask, sum) };
    }
}

#[derive(Clone, Copy)]
struct Term {
    input: *const u8,
    matrix: i64,
}

const _: () = assert!(core::mem::size_of::<Term>() * 32 == 512);

fn scalar_tail(row: &[u8], inputs: &[&[u8]], output: &mut [u8], start: usize) {
    let end = start + output.len();
    output.fill(0);
    for (&coefficient, input) in row.iter().zip(inputs) {
        if coefficient == 0 {
            continue;
        }
        for (byte, &input) in output.iter_mut().zip(&input[start..end]) {
            *byte ^= if coefficient == 1 {
                input
            } else {
                super::super::mul(coefficient, input)
            };
        }
    }
}

macro_rules! dot_kernel {
    ($name:ident, $pair:ident, $features:literal, $width:literal, $zero:ident, $load:ident,
     $broadcast:ident, $affine:ident, $xor:ident, $store:ident) => {
        /// # Safety
        /// The selected ISA is available. Both rows have inputs.len() <= 32
        /// coefficients. The outputs are equally long and span at least four
        /// vectors, and all inputs cover start..start+output.len().
        #[target_feature(enable = $features)]
        unsafe fn $pair(rows: &[&[u8]; 2], inputs: &[&[u8]], [a, b]: [&mut [u8]; 2], start: usize) {
            let mut matrices = [(0i64, 0i64); 32];
            let matrices = &mut matrices[..inputs.len()];
            for ((term, &x), &y) in matrices.iter_mut().zip(rows[0]).zip(rows[1]) {
                *term = (
                    GFNI_MULTIPLY_MATRICES[x as usize],
                    GFNI_MULTIPLY_MATRICES[y as usize],
                );
            }
            let tail = a.len() % (PAIR_VECTORS * $width);
            // One extra vector is enough for a small remainder. In particular,
            // a 257-byte row must not recompute almost an entire 256-byte batch.
            let short_tail = (1..=$width).contains(&tail);
            let span = if short_tail { a.len() - tail } else { a.len() };
            for offset in super::super::overwrite_offsets::<{ PAIR_VECTORS * $width }>(0, span) {
                let mut left = [$zero(); PAIR_VECTORS];
                let mut right = [$zero(); PAIR_VECTORS];
                // SAFETY: every offset covers four full unaligned vectors.
                // Both sums use only the immutable inputs, so overlapping the
                // last batch recomputes the same bytes in each destination.
                unsafe {
                    for (input, &(x, y)) in inputs.iter().zip(matrices.iter()) {
                        let x = $broadcast(x);
                        let y = $broadcast(y);
                        let src = input.as_ptr().add(start + offset);
                        for i in 0..PAIR_VECTORS {
                            let v = $load(src.add(i * $width).cast());
                            left[i] = $xor(left[i], $affine::<0>(v, x));
                            right[i] = $xor(right[i], $affine::<0>(v, y));
                        }
                    }
                    for i in 0..PAIR_VECTORS {
                        $store(a.as_mut_ptr().add(offset + i * $width).cast(), left[i]);
                        $store(b.as_mut_ptr().add(offset + i * $width).cast(), right[i]);
                    }
                }
            }
            if short_tail {
                let offset = a.len() - $width;
                let mut left = $zero();
                let mut right = $zero();
                // SAFETY: the last vector ends at the checked chunk boundary.
                // As above, both results are overwrites from immutable inputs.
                unsafe {
                    for (input, &(x, y)) in inputs.iter().zip(matrices.iter()) {
                        let v = $load(input.as_ptr().add(start + offset).cast());
                        left = $xor(left, $affine::<0>(v, $broadcast(x)));
                        right = $xor(right, $affine::<0>(v, $broadcast(y)));
                    }
                    $store(a.as_mut_ptr().add(offset).cast(), left);
                    $store(b.as_mut_ptr().add(offset).cast(), right);
                }
            }
        }

        /// # Safety
        /// The CPU supports the declared ISA. There are 4..=32 equally sized
        /// inputs and the same number of coefficients; every input covers
        /// start..start+output.len(). Output is a valid exclusive byte slice.
        #[target_feature(enable = $features)]
        unsafe fn $name(row: &[u8], inputs: &[&[u8]], output: &mut [u8], start: usize) {
            if output.len() < $width {
                return scalar_tail(row, inputs, output, start);
            }
            // A few vectors don't amortize the per-row term array. Accumulate
            // directly and reuse the checked final-vector overwrite rule.
            if output.len() < 4 * $width {
                for offset in super::super::overwrite_offsets::<$width>(0, output.len()) {
                    let mut sum = $zero();
                    // SAFETY: every offset fits a full vector in this chunk.
                    // Each input covers the chunk at start, and the destination
                    // is overwritten only after all input terms have been read.
                    unsafe {
                        for (&c, input) in row.iter().zip(inputs) {
                            let matrix = $broadcast(GFNI_MULTIPLY_MATRICES[c as usize]);
                            let v = $load(input.as_ptr().add(start + offset).cast());
                            sum = $xor(sum, $affine::<0>(v, matrix));
                        }
                        $store(output.as_mut_ptr().add(offset).cast(), sum);
                    }
                }
                return;
            }
            // Fill from both ends in one pass. The two ranges cannot cross:
            // each input contributes at most one term. Unit terms only XOR,
            // so their order does not affect the result.
            let mut terms = [Term {
                input: core::ptr::null(),
                matrix: 0,
            }; 32];
            let mut general = 0;
            let mut unit_start = terms.len();
            for (&coefficient, input) in row.iter().zip(inputs) {
                if coefficient > 1 {
                    terms[general] = Term {
                        input: input.as_ptr(),
                        matrix: GFNI_MULTIPLY_MATRICES[coefficient as usize],
                    };
                    general += 1;
                } else if coefficient == 1 {
                    unit_start -= 1;
                    terms[unit_start].input = input.as_ptr();
                }
            }
            let products = &terms[..general];
            let copies = &terms[unit_start..];
            if products.is_empty() && copies.is_empty() {
                output.fill(0);
                return;
            }
            // Reuse each matrix broadcast and input pointer for four vectors.
            // The four independent output sums remain in registers throughout
            // the complete row; no intermediate output is loaded or stored.
            let batch = $width * 4;
            let batched = output.len() / batch * batch;
            for offset in (0..batched).step_by(batch) {
                let at = start + offset;
                let mut a = $zero();
                let mut b = $zero();
                let mut c = $zero();
                let mut d = $zero();
                // SAFETY: each batch covers four complete vectors inside the
                // checked output chunk and every input. Every live term keeps
                // its borrowed allocation provenance. The ISA and unaligned
                // access requirements are identical to the single-vector path.
                unsafe {
                    for plan in products {
                        let input = plan.input.add(at);
                        let matrix = $broadcast(plan.matrix);
                        a = $xor(a, $affine::<0>($load(input.cast()), matrix));
                        b = $xor(b, $affine::<0>($load(input.add($width).cast()), matrix));
                        c = $xor(c, $affine::<0>($load(input.add($width * 2).cast()), matrix));
                        d = $xor(d, $affine::<0>($load(input.add($width * 3).cast()), matrix));
                    }
                    for plan in copies {
                        let input = plan.input.add(at);
                        a = $xor(a, $load(input.cast()));
                        b = $xor(b, $load(input.add($width).cast()));
                        c = $xor(c, $load(input.add($width * 2).cast()));
                        d = $xor(d, $load(input.add($width * 3).cast()));
                    }
                    let destination = output.as_mut_ptr().add(offset);
                    $store(destination.cast(), a);
                    $store(destination.add($width).cast(), b);
                    $store(destination.add($width * 2).cast(), c);
                    $store(destination.add($width * 3).cast(), d);
                }
            }
            if batched == output.len() {
                return;
            }
            let (groups, tail) = products.as_chunks::<4>();
            let (units, unit_tail) = copies.as_chunks::<4>();
            for offset in super::super::overwrite_offsets::<$width>(batched, output.len()) {
                let at = start + offset;
                let mut a = $zero();
                let mut b = $zero();
                let mut c = $zero();
                let mut d = $zero();
                // SAFETY: each full vector lies inside the validated input
                // range and output chunk. Every live term retains the input allocation provenance; only
                // initialized term prefixes are read. Matrix words are initialized, and the ISA is
                // established by this function's contract. Unaligned loads and
                // stores impose no stronger caller alignment requirement.
                unsafe {
                    for plan in groups {
                        a = $xor(
                            a,
                            $affine::<0>(
                                $load(plan[0].input.add(at).cast()),
                                $broadcast(plan[0].matrix),
                            ),
                        );
                        b = $xor(
                            b,
                            $affine::<0>(
                                $load(plan[1].input.add(at).cast()),
                                $broadcast(plan[1].matrix),
                            ),
                        );
                        c = $xor(
                            c,
                            $affine::<0>(
                                $load(plan[2].input.add(at).cast()),
                                $broadcast(plan[2].matrix),
                            ),
                        );
                        d = $xor(
                            d,
                            $affine::<0>(
                                $load(plan[3].input.add(at).cast()),
                                $broadcast(plan[3].matrix),
                            ),
                        );
                    }
                    for plan in units {
                        a = $xor(a, $load(plan[0].input.add(at).cast()));
                        b = $xor(b, $load(plan[1].input.add(at).cast()));
                        c = $xor(c, $load(plan[2].input.add(at).cast()));
                        d = $xor(d, $load(plan[3].input.add(at).cast()));
                    }
                    let mut sum = $xor($xor(a, b), $xor(c, d));
                    for plan in tail {
                        sum = $xor(
                            sum,
                            $affine::<0>($load(plan.input.add(at).cast()), $broadcast(plan.matrix)),
                        );
                    }
                    for plan in unit_tail {
                        sum = $xor(sum, $load(plan.input.add(at).cast()));
                    }
                    $store(output.as_mut_ptr().add(offset).cast(), sum);
                }
            }
        }
    };
}

dot_kernel!(
    dot_avx2,
    pair_avx2,
    "gfni,avx2",
    32,
    _mm256_setzero_si256,
    _mm256_loadu_si256,
    _mm256_set1_epi64x,
    _mm256_gf2p8affine_epi64_epi8,
    _mm256_xor_si256,
    _mm256_storeu_si256
);
dot_kernel!(
    dot_avx512,
    pair_avx512,
    "gfni,avx512f,avx512bw",
    64,
    _mm512_setzero_si512,
    _mm512_loadu_si512,
    _mm512_set1_epi64,
    _mm512_gf2p8affine_epi64_epi8,
    _mm512_xor_si512,
    _mm512_storeu_si512
);

#[cfg(test)]
mod tests;
