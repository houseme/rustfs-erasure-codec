extern crate alloc;

use alloc::vec::Vec;
use smallvec::SmallVec;

use crate::galois_8::codegen::SelectedEncodeKernel;

use crate::Field;
use crate::errors::Error;
use crate::matrix::MatrixRows;

use super::{
    CODE_SLICE_DEFAULT_CHUNK_BYTES, CODE_SLICE_LARGE_CHUNK_BYTES, CODE_SLICE_MIN_CHUNK_BYTES,
    ReedSolomon, leopard,
};

// AVX-512-only generated kernels need enough data to amortize preparation.
// Keep smaller shards on the existing streaming path.
const AVX512_CODEGEN_MIN_SHARD_BYTES: usize = 32 * 1024;

struct ShardChange<'a, E> {
    index: usize,
    old: &'a [E],
    new: &'a [E],
}

// Compare blocks rather than individual elements so byte slices can use
// optimized equality. Keep one contiguous kernel call per row even when
// several disjoint writes land in the same coding chunk.
fn changed_range<E: PartialEq>(old: &[E], new: &[E]) -> Option<core::ops::Range<usize>> {
    const BLOCK: usize = 256;
    if old.len() <= BLOCK {
        return Some(0..old.len());
    }
    // Index both ends from the same boundary, even for an uneven final block.
    let mut blocks = old.chunks(BLOCK).zip(new.chunks(BLOCK)).enumerate();
    let (first, _) = blocks.find(|(_, (a, b))| a != b)?;
    let last = blocks.rfind(|(_, (a, b))| a != b).map_or(first, |(i, _)| i);
    Some(first * BLOCK..old.len().min((last + 1) * BLOCK))
}

/// Borrow contiguous or planned survivor inputs in coefficient-column order.
trait CodingInputs<E> {
    type Shard: AsRef<[E]>;
    fn len(&self) -> usize;
    fn contiguous(&self) -> Option<&[Self::Shard]> {
        None
    }
    fn iter<'a>(&'a self) -> impl Iterator<Item = &'a Self::Shard>
    where
        Self::Shard: 'a;
}

impl<E, T: AsRef<[E]>> CodingInputs<E> for [T] {
    type Shard = T;
    fn len(&self) -> usize {
        self.len()
    }
    fn contiguous(&self) -> Option<&[T]> {
        Some(self)
    }
    fn iter<'a>(&'a self) -> impl Iterator<Item = &'a T>
    where
        T: 'a,
    {
        self.iter()
    }
}

struct SelectedInputs<'a, T> {
    shards: &'a [T],
    indices: &'a [usize],
}

impl<E, T: AsRef<[E]>> CodingInputs<E> for SelectedInputs<'_, T> {
    type Shard = T;
    fn len(&self) -> usize {
        self.indices.len()
    }
    fn iter<'a>(&'a self) -> impl Iterator<Item = &'a T>
    where
        T: 'a,
    {
        self.indices.iter().map(|&index| &self.shards[index])
    }
}

/// Reborrow output shards without allocating a table of mutable references.
/// Slice and selected-output adapters share the same coding loop and arithmetic.
trait CodingOutputs<E> {
    type Shard: AsMut<[E]>;
    fn len(&self) -> usize;
    fn contiguous(&mut self) -> Option<&mut [Self::Shard]> {
        None
    }
    fn iter_mut<'a>(&'a mut self) -> impl Iterator<Item = &'a mut Self::Shard>
    where
        Self::Shard: 'a;
}

struct SliceOutputs<'a, U> {
    shards: &'a mut [U],
}

impl<E, U: AsMut<[E]>> CodingOutputs<E> for SliceOutputs<'_, U> {
    type Shard = U;
    fn len(&self) -> usize {
        self.shards.len()
    }
    fn contiguous(&mut self) -> Option<&mut [U]> {
        Some(self.shards)
    }
    fn iter_mut<'a>(&'a mut self) -> impl Iterator<Item = &'a mut U>
    where
        U: 'a,
    {
        self.shards.iter_mut()
    }
}

struct SelectedOutputs<'a, U> {
    shards: &'a mut [U],
    indices: &'a [usize],
    offset: usize,
}

impl<E, U: AsMut<[E]>> CodingOutputs<E> for SelectedOutputs<'_, U> {
    type Shard = U;
    fn len(&self) -> usize {
        self.indices.len()
    }
    fn iter_mut<'a>(&'a mut self) -> impl Iterator<Item = &'a mut U>
    where
        U: 'a,
    {
        let offset = self.offset;
        let mut remaining = self.shards.iter_mut();
        let mut next = 0;
        self.indices.iter().map(move |&index| {
            // The validated plan supplies sorted, distinct in-range targets.
            // IterMut consumes each selected owner once, proving disjointness.
            let index = index - offset;
            let output = remaining
                .nth(index - next)
                .expect("validated output target");
            next = index + 1;
            output
        })
    }
}

/// Checked native byte views shared by Classic generated kernels and Leopard.
/// Failed preparation never modifies an output shard.
struct ByteShardViews<'a, const DATA: usize, const PARITY: usize> {
    data: SmallVec<&'a [u8], DATA>,
    parity: SmallVec<&'a mut [u8], PARITY>,
}

// Generated kernels support at most 12 data and 4 parity shards. Leopard keeps
// its wider inline storage while using the same complete view validation.
type NativeByteShardViews<'a> = ByteShardViews<'a, 12, 4>;
type LeopardByteShardViews<'a> = ByteShardViews<'a, 32, 32>;

impl<'a, const DATA: usize, const PARITY: usize> ByteShardViews<'a, DATA, PARITY> {
    #[inline]
    fn prepare<F, T, U>(data: &'a [T], parity: &'a mut [U], shard_len: usize) -> Result<Self, Error>
    where
        F: Field,
        F::Elem: 'a,
        T: AsRef<[F::Elem]>,
        U: AsMut<[F::Elem]>,
    {
        let mut data_bytes = SmallVec::with_capacity(data.len());
        for input in data {
            let slice = input.as_ref();
            if slice.len() != shard_len {
                return Err(Error::IncorrectShardSize);
            }
            let bytes = F::as_gf8_slice(slice).ok_or(Error::UnsupportedCodecFamily)?;
            if bytes.len() != shard_len {
                return Err(Error::IncorrectShardSize);
            }
            data_bytes.push(bytes);
        }
        let mut parity_bytes = SmallVec::with_capacity(parity.len());
        for output in parity {
            let slice = output.as_mut();
            if slice.len() != shard_len {
                return Err(Error::IncorrectShardSize);
            }
            let bytes = F::as_gf8_slice_mut(slice).ok_or(Error::UnsupportedCodecFamily)?;
            if bytes.len() != shard_len {
                return Err(Error::IncorrectShardSize);
            }
            parity_bytes.push(bytes);
        }
        Ok(Self {
            data: data_bytes,
            parity: parity_bytes,
        })
    }
}

#[derive(Clone, Copy)]
enum NativeEncodeExecution {
    Serial,
    #[cfg(all(
        feature = "std",
        any(rse_aarch64_neon, feature = "experimental-parallel-multi-output")
    ))]
    Parallel(super::ParallelDecision),
}

impl NativeEncodeExecution {
    #[cfg(feature = "std")]
    fn for_parallel_decision(
        data_shards: usize,
        parity_shards: usize,
        shard_len: usize,
        decision: super::ParallelDecision,
    ) -> Option<Self> {
        if !decision.use_parallel {
            return Some(Self::Serial);
        }
        // Keep the measured default boundary. The opt-in extension reuses the
        // same checked kernels and bounded transposed jobs for other shapes.
        #[cfg(feature = "experimental-parallel-multi-output")]
        if (2..=12).contains(&data_shards)
            && (2..=4).contains(&parity_shards)
            && shard_len >= 256 * 1024
            && (2..=4).contains(&decision.jobs)
        {
            return Some(Self::Parallel(decision));
        }
        #[cfg(rse_aarch64_neon)]
        if (data_shards, parity_shards) == (10, 4)
            && shard_len >= 1024 * 1024
            && (2..=4).contains(&decision.jobs)
        {
            return Some(Self::Parallel(decision));
        }
        let _ = (data_shards, parity_shards, shard_len);
        None
    }
}

struct PreparedNativeEncode<'a> {
    kernel: SelectedEncodeKernel,
    execution: NativeEncodeExecution,
    rows: SmallVec<&'a [u8], 4>,
    shards: NativeByteShardViews<'a>,
    shard_len: usize,
}

impl PreparedNativeEncode<'_> {
    /// Execute in place so the inline shard views are not copied into another
    /// stack frame. Errors never switch algorithms after parity has been written.
    fn execute(&mut self) -> Result<usize, Error> {
        let Self {
            kernel,
            execution,
            rows,
            shards,
            shard_len,
        } = self;
        let ByteShardViews { data, parity } = shards;
        match *execution {
            NativeEncodeExecution::Serial => {
                kernel.execute(rows, data, parity, *shard_len)?;
                Ok(*shard_len)
            }
            #[cfg(all(
                feature = "std",
                any(rse_aarch64_neon, feature = "experimental-parallel-multi-output")
            ))]
            NativeEncodeExecution::Parallel(decision) => {
                use rayon::prelude::*;

                let mut jobs = split_native_encode_jobs(parity, *shard_len, decision.jobs);
                let chunk_len = decision.chunk_len.max(1);
                let effective_chunk_len = chunk_len.min(jobs[0].outputs[0].len());
                jobs.par_iter_mut().try_for_each(|job| {
                    let job_len = job.outputs[0].len();
                    for offset in (0..job_len).step_by(chunk_len) {
                        let end = offset.saturating_add(chunk_len).min(job_len);
                        let inputs: SmallVec<&[u8], 12> = data
                            .iter()
                            .map(|input| &input[job.start + offset..job.start + end])
                            .collect();
                        let mut outputs: SmallVec<&mut [u8], 4> = job
                            .outputs
                            .iter_mut()
                            .map(|output| &mut output[offset..end])
                            .collect();
                        kernel.execute(rows, &inputs, &mut outputs, end - offset)?;
                    }
                    Ok::<_, Error>(())
                })?;
                Ok(effective_chunk_len)
            }
        }
    }
}

#[cfg(all(
    feature = "std",
    any(rse_aarch64_neon, feature = "experimental-parallel-multi-output")
))]
struct NativeEncodeJob<'a> {
    start: usize,
    outputs: SmallVec<&'a mut [u8], 4>,
}

// Native parallel eligibility permits at most four jobs and four outputs;
// both dimensions stay on the stack without reserving unused 32-job storage.
#[cfg(all(
    feature = "std",
    any(rse_aarch64_neon, feature = "experimental-parallel-multi-output")
))]
fn split_native_encode_jobs<'a>(
    parity: &'a mut [&mut [u8]],
    shard_len: usize,
    job_limit: usize,
) -> SmallVec<NativeEncodeJob<'a>, 4> {
    let group_len = shard_len.div_ceil(job_limit).div_ceil(64) * 64;
    let job_count = shard_len.div_ceil(group_len);
    let mut jobs: SmallVec<NativeEncodeJob<'a>, 4> = (0..job_count)
        .map(|index| NativeEncodeJob {
            start: index * group_len,
            outputs: SmallVec::new(),
        })
        .collect();
    for output in parity {
        for (job, chunk) in jobs.iter_mut().zip(output.chunks_mut(group_len)) {
            job.outputs.push(chunk);
        }
    }
    jobs
}

impl<F: Field> ReedSolomon<F> {
    pub(crate) fn code_some_slices<T: AsRef<[F::Elem]>, U: AsMut<[F::Elem]>>(
        &self,
        matrix_rows: &(impl MatrixRows<F::Elem> + ?Sized),
        inputs: &[T],
        outputs: &mut [U],
    ) {
        self.code_some_slices_chunked(matrix_rows, inputs, outputs);
    }

    /// Keep the bounded native metadata in its final callee frame; unsupported
    /// fields, views and shapes fall back before any output write.
    #[cfg(any(rse_x86_gfni, rse_x86_avx2, rse_x86_avx512))]
    #[inline(never)]
    fn try_byte_rows<T: AsRef<[F::Elem]>, U: AsMut<[F::Elem]>>(
        matrix_rows: &(impl MatrixRows<F::Elem> + ?Sized),
        inputs: &[T],
        outputs: &mut [U],
        shard_len: usize,
        execute: impl FnOnce(&[&[u8]], &[&[u8]], &mut [&mut [u8]]) -> bool,
    ) -> bool {
        let mut rows: SmallVec<&[u8], 4> = SmallVec::new();
        for index in 0..matrix_rows.len() {
            let Some(bytes) = F::as_gf8_slice(matrix_rows.row(index)) else {
                return false;
            };
            if bytes.len() != inputs.len() {
                return false;
            }
            rows.push(bytes);
        }
        let Ok(mut views) = ByteShardViews::<32, 4>::prepare::<F, _, _>(inputs, outputs, shard_len)
        else {
            return false;
        };
        execute(&rows, &views.data, &mut views.parity)
    }

    /// Use table rows only after reconstruction has obtained stable slice views.
    #[cfg(feature = "experimental-pr1-kernels")]
    #[inline]
    pub(crate) fn code_reconstruction_slices(
        &self,
        matrix_rows: &(impl MatrixRows<F::Elem> + ?Sized),
        inputs: &[&[F::Elem]],
        outputs: &mut [&mut [F::Elem]],
    ) {
        #[cfg(all(
            feature = "experimental-pr1-kernels",
            any(rse_x86_avx2, rse_x86_avx512)
        ))]
        {
            let shard_len = inputs.first().map_or(0, |input| input.len());
            if inputs.len() == self.data_shard_count()
                && matrix_rows.len() == outputs.len()
                && F::ORDER == 256
                && let Some(kernel) =
                    crate::galois_8::x86::table_rows::SelectedTableRowKernel::select(
                        inputs.len(),
                        outputs.len(),
                        shard_len,
                    )
                && Self::try_table_rows(
                    kernel,
                    matrix_rows,
                    inputs,
                    outputs,
                    shard_len,
                    self.code_chunk_len(shard_len),
                )
            {
                #[cfg(feature = "std")]
                self.runtime_profile_metrics.record_code_some(
                    false,
                    shard_len,
                    inputs.len(),
                    outputs.len(),
                    self.code_chunk_len(shard_len),
                );
                return;
            }
        }
        self.code_some_slices(matrix_rows, inputs, outputs);
    }

    pub(crate) fn code_some_slices_chunked<T: AsRef<[F::Elem]>, U: AsMut<[F::Elem]>>(
        &self,
        matrix_rows: &(impl MatrixRows<F::Elem> + ?Sized),
        inputs: &[T],
        outputs: &mut [U],
    ) {
        self.code_some_slices_with_outputs(
            matrix_rows,
            inputs,
            &mut SliceOutputs { shards: outputs },
        );
    }

    /// Code validated sparse outputs through the same checked dispatch and loop.
    pub(crate) fn code_selected_slices<T: AsRef<[F::Elem]>, U: AsMut<[F::Elem]>>(
        &self,
        matrix_rows: &(impl MatrixRows<F::Elem> + ?Sized),
        inputs: &[T],
        outputs: &mut [U],
        indices: &[usize],
        offset: usize,
    ) {
        self.code_some_slices_with_outputs(
            matrix_rows,
            inputs,
            &mut SelectedOutputs {
                shards: outputs,
                indices,
                offset,
            },
        );
    }

    /// Keep selected survivor lookup separate from disjoint output owners.
    pub(crate) fn code_selected_inputs<T: AsRef<[F::Elem]>, U: AsMut<[F::Elem]>>(
        &self,
        matrix_rows: &(impl MatrixRows<F::Elem> + ?Sized),
        inputs: &[T],
        indices: &[usize],
        outputs: &mut [U],
    ) {
        self.code_some_slices_with_outputs(
            matrix_rows,
            &SelectedInputs {
                shards: inputs,
                indices,
            },
            &mut SliceOutputs { shards: outputs },
        );
    }

    #[cfg(all(
        feature = "experimental-pr1-kernels",
        any(rse_x86_avx2, rse_x86_avx512)
    ))]
    #[inline(never)]
    fn try_table_rows<T: AsRef<[F::Elem]>, U: AsMut<[F::Elem]>>(
        kernel: crate::galois_8::x86::table_rows::SelectedTableRowKernel,
        matrix_rows: &(impl MatrixRows<F::Elem> + ?Sized),
        inputs: &[T],
        outputs: &mut [U],
        shard_len: usize,
        chunk_len: usize,
    ) -> bool {
        let mut rows: SmallVec<&[u8], 4> = SmallVec::new();
        for index in 0..matrix_rows.len() {
            let Some(bytes) = F::as_gf8_slice(matrix_rows.row(index)) else {
                return false;
            };
            if bytes.len() != inputs.len() {
                return false;
            }
            rows.push(bytes);
        }
        let Ok(mut views) = ByteShardViews::<16, 4>::prepare::<F, _, _>(inputs, outputs, shard_len)
        else {
            return false;
        };
        kernel
            .execute(&rows, &views.data, &mut views.parity, shard_len, chunk_len)
            .is_ok()
    }

    #[cfg(rse_x86_gfni)]
    fn try_gfni_outputs<T: AsRef<[F::Elem]>>(
        kernel: crate::galois_8::x86::gfni_rows::SelectedRowKernel,
        matrix_rows: &(impl MatrixRows<F::Elem> + ?Sized),
        inputs: &[T],
        outputs: &mut impl CodingOutputs<F::Elem>,
        shard_len: usize,
        chunk_len: usize,
    ) -> bool {
        let execute = |rows: &[&[u8]], data: &[&[u8]], parity: &mut [&mut [u8]]| {
            kernel
                .execute(rows, data, parity, shard_len, chunk_len)
                .is_ok()
        };
        if let Some(contiguous) = outputs.contiguous() {
            Self::try_byte_rows(matrix_rows, inputs, contiguous, shard_len, execute)
        } else {
            // SelectedRowKernel permits at most four outputs, kept inline.
            let mut views: SmallVec<&mut [F::Elem], 4> =
                outputs.iter_mut().map(|output| output.as_mut()).collect();
            Self::try_byte_rows(matrix_rows, inputs, &mut views, shard_len, execute)
        }
    }

    fn code_some_slices_with_outputs(
        &self,
        matrix_rows: &(impl MatrixRows<F::Elem> + ?Sized),
        inputs: &(impl CodingInputs<F::Elem> + ?Sized),
        outputs: &mut impl CodingOutputs<F::Elem>,
    ) {
        let shard_len = inputs
            .iter()
            .next()
            .map(|input| input.as_ref().len())
            .unwrap_or(0);
        if shard_len == 0 {
            return;
        }

        let chunk_len = self.code_chunk_len(shard_len);
        #[cfg(feature = "std")]
        self.runtime_profile_metrics.record_code_some(
            false,
            shard_len,
            inputs.len(),
            outputs.len(),
            chunk_len,
        );
        // Keep the selected backend, including explicit overrides. A short
        // 4+2 stripe can share each input load across both parity rows.
        #[cfg(any(rse_x86_avx2, rse_x86_avx512, rse_x86_gfni))]
        if F::ORDER == 256
            && (32..=512).contains(&shard_len)
            && chunk_len >= shard_len
            && self.data_shard_count() == 4
            && matrix_rows.len() == 2
            && let Some([a, b, c, d]) = inputs.contiguous()
            && let Some([x, y]) = outputs.contiguous()
            && crate::galois_8::x86::try_four_two::<F, _, _>(
                [matrix_rows.row(0), matrix_rows.row(1)],
                [a, b, c, d],
                [x, y],
                shard_len,
            )
            .is_some()
        {
            return;
        }
        #[cfg(rse_x86_gfni)]
        if inputs.len() == self.data_shard_count()
            && matrix_rows.len() == outputs.len()
            // Complete checked views below provide the Field opt-in directly;
            // do not repeat the empty probes from try_native_encode.
            && F::ORDER == 256
            && let Some(kernel) =
                crate::galois_8::x86::gfni_rows::SelectedRowKernel::select(
                    inputs.len(), outputs.len(), shard_len,
                )
        {
            let executed = if let Some(contiguous) = inputs.contiguous() {
                Self::try_gfni_outputs(
                    kernel,
                    matrix_rows,
                    contiguous,
                    outputs,
                    shard_len,
                    chunk_len,
                )
            } else {
                // Native selection bounds this adapter to 32 input references.
                // Wide plans retain indexed access in the shared arithmetic loop.
                let views: SmallVec<&[F::Elem], 32> =
                    inputs.iter().map(|input| input.as_ref()).collect();
                Self::try_gfni_outputs(kernel, matrix_rows, &views, outputs, shard_len, chunk_len)
            };
            if executed {
                return;
            }
        }
        // Short multi-output table rows fit in registers. Reuse the checked
        // byte views so a failed Field conversion never publishes a prefix.
        #[cfg(any(rse_x86_avx2, rse_x86_avx512))]
        if F::ORDER == 256
            && (64..=256).contains(&shard_len)
            && chunk_len >= shard_len
            && (5..=32).contains(&inputs.len())
            && inputs.len() == self.data_shard_count()
            && (2..=4).contains(&outputs.len())
            && matrix_rows.len() == outputs.len()
            && let Some(kernel) = crate::galois_8::x86::ShortTableKernel::select()
            && let Some(data) = inputs.contiguous()
            && let Some(parity) = outputs.contiguous()
            && Self::try_byte_rows(
                matrix_rows,
                data,
                parity,
                shard_len,
                |rows, inputs, outputs| kernel.execute(rows, inputs, outputs),
            )
        {
            return;
        }
        let mut start = 0;
        while start < shard_len {
            let end = core::cmp::min(start + chunk_len, shard_len);
            for (i_input, input) in inputs.iter().enumerate().take(self.data_shard_count()) {
                self.code_single_slice_range_with_outputs(
                    matrix_rows,
                    i_input,
                    input.as_ref(),
                    outputs,
                    start,
                    end,
                );
            }
            start = end;
        }
    }

    pub(crate) fn code_chunk_len(&self, shard_len: usize) -> usize {
        let chunk = Self::serial_code_chunk_len(shard_len);

        core::cmp::min(chunk, shard_len)
    }

    fn serial_code_chunk_len(shard_len: usize) -> usize {
        if shard_len <= CODE_SLICE_MIN_CHUNK_BYTES {
            shard_len
        } else if shard_len <= CODE_SLICE_DEFAULT_CHUNK_BYTES {
            CODE_SLICE_MIN_CHUNK_BYTES
        } else if shard_len <= 4 * 1024 * 1024 {
            CODE_SLICE_DEFAULT_CHUNK_BYTES
        } else {
            CODE_SLICE_LARGE_CHUNK_BYTES
        }
    }

    #[cfg(feature = "std")]
    pub(crate) fn code_some_slices_par_chunked_with_jobs<T, U>(
        &self,
        matrix_rows: &(impl MatrixRows<F::Elem> + Sync + ?Sized),
        inputs: &[T],
        outputs: &mut [U],
        chunk_len: usize,
        jobs: usize,
    ) where
        F::Elem: Send + Sync,
        T: AsRef<[F::Elem]> + Sync,
        U: AsMut<[F::Elem]> + Send,
    {
        let shard_len = inputs
            .first()
            .map(|input| input.as_ref().len())
            .unwrap_or(0);
        if shard_len == 0 {
            return;
        }
        self.runtime_profile_metrics.record_code_some(
            true,
            shard_len,
            inputs.len(),
            outputs.len(),
            chunk_len,
        );
        let chunk_count = shard_len.div_ceil(chunk_len);
        if outputs.len() <= 2 && chunk_count > 1 {
            self.runtime_profile_metrics
                .record_code_some_small_output_chunk_parallel(outputs.len(), chunk_count);
        }
        let data_shard_count = self.data_shard_count();
        super::parallel::for_each_output_chunk(
            outputs,
            shard_len,
            chunk_len,
            jobs,
            |row, start, output_chunk| {
                let matrix_row = matrix_rows.row(row);
                let end = start + output_chunk.len();
                F::mul_slice(matrix_row[0], &inputs[0].as_ref()[start..end], output_chunk);
                for i_input in 1..data_shard_count {
                    F::mul_slice_add(
                        matrix_row[i_input],
                        &inputs[i_input].as_ref()[start..end],
                        output_chunk,
                    );
                }
            },
        );
    }

    #[cfg(feature = "std")]
    fn code_single_slice_par_chunked<U: AsMut<[F::Elem]> + Send>(
        &self,
        matrix_rows: &(impl MatrixRows<F::Elem> + Sync + ?Sized),
        i_input: usize,
        input: &[F::Elem],
        outputs: &mut [U],
        chunk_len: usize,
        jobs: usize,
    ) where
        F::Elem: Send + Sync,
    {
        let shard_len = input.len();
        if shard_len == 0 {
            return;
        }
        self.runtime_profile_metrics
            .record_code_single(true, shard_len, outputs.len(), chunk_len);
        super::parallel::for_each_output_chunk(
            outputs,
            shard_len,
            chunk_len,
            jobs,
            |row, start, output_chunk| {
                let coefficient = matrix_rows.row(row)[i_input];
                let input_chunk = &input[start..start + output_chunk.len()];
                if i_input == 0 {
                    F::mul_slice(coefficient, input_chunk, output_chunk);
                } else {
                    F::mul_slice_add(coefficient, input_chunk, output_chunk);
                }
            },
        );
    }

    pub(crate) fn code_single_slice_range<U: AsMut<[F::Elem]>>(
        &self,
        matrix_rows: &(impl MatrixRows<F::Elem> + ?Sized),
        i_input: usize,
        input: &[F::Elem],
        outputs: &mut [U],
        start: usize,
        end: usize,
    ) {
        self.code_single_slice_range_with_outputs(
            matrix_rows,
            i_input,
            input,
            &mut SliceOutputs { shards: outputs },
            start,
            end,
        );
    }

    fn code_single_slice_range_with_outputs(
        &self,
        matrix_rows: &(impl MatrixRows<F::Elem> + ?Sized),
        i_input: usize,
        input: &[F::Elem],
        outputs: &mut impl CodingOutputs<F::Elem>,
        start: usize,
        end: usize,
    ) {
        let input = &input[start..end];
        outputs.iter_mut().enumerate().for_each(|(i_row, output)| {
            let matrix_row_to_use = matrix_rows.row(i_row)[i_input];
            let output = &mut output.as_mut()[start..end];

            if i_input == 0 {
                F::mul_slice(matrix_row_to_use, input, output);
            } else {
                F::mul_slice_add(matrix_row_to_use, input, output);
            }
        })
    }

    pub(crate) fn code_single_slice<U: AsMut<[F::Elem]>>(
        &self,
        matrix_rows: &(impl MatrixRows<F::Elem> + ?Sized),
        i_input: usize,
        input: &[F::Elem],
        outputs: &mut [U],
    ) {
        #[cfg(feature = "std")]
        self.runtime_profile_metrics.record_code_single(
            false,
            input.len(),
            outputs.len(),
            input.len(),
        );
        self.code_single_slice_range(matrix_rows, i_input, input, outputs, 0, input.len());
    }

    pub(crate) fn fast_one_parity_enabled(&self) -> bool {
        self.options.fast_one_parity && self.parity_shard_count() == 1
    }

    /// Prepare and execute native views in their final scoped storage. Returning
    /// only the result keeps inline metadata out of the caller's return slot.
    /// Unsupported or inconsistent Field views still use the generic Classic
    /// path; execution errors never fall back after parity has been modified.
    // Keep native preparation out of the small-shard path on AVX-512-only builds.
    #[cfg_attr(all(rse_x86_avx512, not(rse_x86_avx2)), inline(never))]
    #[cfg_attr(not(all(rse_x86_avx512, not(rse_x86_avx2))), inline)]
    fn try_native_encode<T, U>(
        &self,
        data: &[T],
        parity: &mut [U],
        shard_len: usize,
        execution: NativeEncodeExecution,
    ) -> Option<Result<usize, Error>>
    where
        T: AsRef<[F::Elem]>,
        U: AsMut<[F::Elem]>,
    {
        if !leopard::is_byte_field::<F>() || !crate::galois_8::generated_encode_allowed() {
            return None;
        }
        // Keep the experimental 6+2 shape off short shards while its
        // generated-kernel preparation cost is being evaluated.
        #[cfg(feature = "experimental-pr1-kernels")]
        if (self.data_shard_count(), self.parity_shard_count()) == (6, 2) && shard_len < 4096 {
            return None;
        }
        let kernel =
            SelectedEncodeKernel::select(self.data_shard_count(), self.parity_shard_count())?;
        let mut prepared = PreparedNativeEncode {
            kernel,
            execution,
            rows: SmallVec::new(),
            shards: NativeByteShardViews::prepare::<F, _, _>(data, parity, shard_len).ok()?,
            shard_len,
        };
        let matrix = self.encoding_format().matrix();
        for index in self.data_shard_count()..self.total_shard_count() {
            let bytes = F::as_gf8_slice(matrix.get_row(index))?;
            if bytes.len() != self.data_shard_count() {
                return None;
            }
            prepared.rows.push(bytes);
        }
        Some(prepared.execute())
    }

    /// Bind stable byte views once, then run the existing GFNI dot-product rows
    /// over disjoint byte jobs. Each row keeps its sum in registers across all
    /// inputs; the same task handles the selected output rows in sequence.
    #[cfg(all(
        feature = "std",
        feature = "experimental-parallel-multi-output",
        rse_x86_gfni
    ))]
    #[inline(never)]
    fn try_gfni_encode_parallel<T, U>(
        &self,
        kernel: crate::galois_8::x86::gfni_rows::SelectedRowKernel,
        data: &[T],
        parity: &mut [U],
        shard_len: usize,
        decision: super::ParallelDecision,
    ) -> Option<Result<usize, Error>>
    where
        T: AsRef<[F::Elem]>,
        U: AsMut<[F::Elem]>,
    {
        use rayon::prelude::*;

        let mut rows: SmallVec<&[u8], 4> = SmallVec::new();
        let matrix = self.encoding_format().matrix();
        for index in self.data_shard_count()..self.total_shard_count() {
            let bytes = F::as_gf8_slice(matrix.get_row(index))?;
            if bytes.len() != data.len() {
                return None;
            }
            rows.push(bytes);
        }
        let mut views =
            ByteShardViews::<32, 4>::prepare::<F, _, _>(data, parity, shard_len).ok()?;
        let mut jobs = split_native_encode_jobs(&mut views.parity, shard_len, decision.jobs);
        let chunk_len = decision.chunk_len.max(1);
        let effective_chunk_len = chunk_len.min(jobs[0].outputs[0].len());
        let result = jobs.par_iter_mut().try_for_each(|job| {
            let job_len = job.outputs[0].len();
            let inputs: SmallVec<&[u8], 32> = views
                .data
                .iter()
                .map(|input| &input[job.start..job.start + job_len])
                .collect();
            kernel.execute(&rows, &inputs, &mut job.outputs, job_len, chunk_len)
        });
        // Once execution begins, propagate any error to the caller. A generic
        // retry could overwrite output that another job has already completed.
        Some(result.map(|()| effective_chunk_len))
    }

    pub(crate) fn encode_fast_one_parity<
        T: AsRef<[F::Elem]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    >(
        &self,
        data: &[T],
        parity: &mut [U],
    ) {
        let first = data[0].as_ref();
        if Self::try_code_blocked_xor(data, parity, first.len()) {
            return;
        }

        let output = parity[0].as_mut();
        output.copy_from_slice(first);
        for input in &data[1..] {
            for (out, value) in output.iter_mut().zip(input.as_ref().iter()) {
                *out = F::add(*out, *value);
            }
        }
    }

    #[inline]
    pub(super) fn try_code_blocked_xor<T: AsRef<[F::Elem]>, U: AsMut<[F::Elem]>>(
        data: &[T],
        output: &mut [U],
        shard_len: usize,
    ) -> bool {
        cfg!(any(target_arch = "aarch64", target_arch = "x86_64"))
            && F::ORDER == 256
            && shard_len >= CODE_SLICE_LARGE_CHUNK_BYTES
            && (4..=16).contains(&data.len())
            && Self::try_code_blocked_xor_with_byte_views(data, output, shard_len)
    }

    #[inline(never)]
    fn try_code_blocked_xor_with_byte_views<T: AsRef<[F::Elem]>, U: AsMut<[F::Elem]>>(
        data: &[T],
        parity: &mut [U],
        shard_len: usize,
    ) -> bool {
        let Ok(mut views) = ByteShardViews::<16, 1>::prepare::<F, _, _>(data, parity, shard_len)
        else {
            return false;
        };
        super::leopard_gf16::ops::xor_shards(views.data.iter().copied(), views.parity[0], 0);
        true
    }

    #[cfg(feature = "std")]
    pub(super) fn encode_fast_one_parity_par<
        T: AsRef<[F::Elem]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    >(
        &self,
        data: &[T],
        parity: &mut [U],
    ) {
        if cfg!(any(target_arch = "aarch64", target_arch = "x86_64")) && F::ORDER == 256 {
            let shard_len = data[0].as_ref().len();
            if Self::try_code_parallel_blocked_xor(data, parity, shard_len, || {
                self.parallel_blocked_xor_group_len(shard_len)
            })
            .is_some()
            {
                return;
            }
        }
        self.encode_fast_one_parity(data, parity);
    }

    #[cfg(feature = "std")]
    pub(super) fn parallel_blocked_xor_group_len(&self, shard_len: usize) -> Option<usize> {
        Self::blocked_xor_group_len(shard_len, self.parallel_policy(shard_len, 1).jobs.min(2))
    }

    #[cfg(feature = "std")]
    pub(super) fn blocked_xor_group_len(shard_len: usize, jobs: usize) -> Option<usize> {
        let jobs = jobs.min(rayon::current_num_threads());
        if jobs < 2 {
            return None;
        }
        // Round up to preserve the requested task cap and align output ranges.
        Some(
            shard_len
                .div_ceil(jobs)
                .next_multiple_of(CODE_SLICE_DEFAULT_CHUNK_BYTES),
        )
    }

    #[cfg(feature = "std")]
    #[inline]
    pub(super) fn try_code_parallel_blocked_xor<T: AsRef<[F::Elem]>, U: AsMut<[F::Elem]>>(
        data: &[T],
        parity: &mut [U],
        shard_len: usize,
        group_len: impl FnOnce() -> Option<usize>,
    ) -> Option<usize> {
        if !cfg!(any(target_arch = "aarch64", target_arch = "x86_64"))
            || F::ORDER != 256
            || shard_len < 4 * 1024 * 1024
            || !(4..=16).contains(&data.len())
        {
            return None;
        }
        let group_len = group_len()?;
        Self::try_code_parallel_blocked_xor_with_byte_views(data, parity, shard_len, group_len)
            .then_some(group_len)
    }

    #[cfg(feature = "std")]
    #[inline(never)]
    fn try_code_parallel_blocked_xor_with_byte_views<T: AsRef<[F::Elem]>, U: AsMut<[F::Elem]>>(
        data: &[T],
        parity: &mut [U],
        shard_len: usize,
        group_len: usize,
    ) -> bool {
        use super::leopard_gf16::ops::xor_shards;
        use rayon::prelude::*;

        let Ok(mut views) = ByteShardViews::<16, 1>::prepare::<F, _, _>(data, parity, shard_len)
        else {
            return false;
        };
        let inputs = &views.data;
        views.parity[0]
            .par_chunks_mut(group_len)
            .enumerate()
            .for_each(|(index, chunk)| {
                xor_shards(inputs.iter().copied(), chunk, index * group_len);
            });
        true
    }

    /// Encode one data shard into all parity shards.
    ///
    /// Not supported for Leopard codec families.
    pub fn encode_single<T, U>(&self, i_data: usize, mut shards: T) -> Result<(), Error>
    where
        T: AsRef<[U]> + AsMut<[U]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    {
        if self.is_leopard_gf8_family() || self.is_leopard_gf16_family() {
            return Err(Error::UnsupportedCodecFamily);
        }
        let slices = shards.as_mut();

        check_slice_index!(data => self, i_data);
        check_piece_count!(all=> self, slices);
        check_slices!(multi => slices);

        let (mut_input, output) = slices.split_at_mut(self.data_shard_count());
        let input = mut_input[i_data].as_ref();

        self.encode_single_sep(i_data, input, output)
    }

    /// Encode one data shard into separate parity slices.
    pub fn encode_single_sep<U: AsRef<[F::Elem]> + AsMut<[F::Elem]>>(
        &self,
        i_data: usize,
        single_data: &[F::Elem],
        parity: &mut [U],
    ) -> Result<(), Error> {
        if self.is_leopard_gf8_family() || self.is_leopard_gf16_family() {
            return Err(Error::UnsupportedCodecFamily);
        }
        check_slice_index!(data => self, i_data);
        check_piece_count!(parity => self, parity);
        check_slices!(multi => parity, single => single_data);

        let parity_rows = self.get_parity_rows();
        self.code_single_slice(&parity_rows, i_data, single_data, parity);

        Ok(())
    }

    // A failed incremental write must be retryable. Check every actual destination
    // before adding any contribution, then keep the same views across chunks.
    #[inline]
    fn collect_incremental_outputs<'a, U: AsMut<[F::Elem]>>(
        parity: &'a mut [U],
        len: usize,
        outputs: &mut SmallVec<&'a mut [F::Elem], 64>,
    ) -> Result<(), Error> {
        outputs.extend(parity.iter_mut().map(AsMut::as_mut));
        if outputs.iter().any(|output| output.len() != len) {
            return Err(Error::IncorrectShardSize);
        }
        Ok(())
    }

    /// Accumulate one indexed data shard into separate parity shards.
    ///
    /// Start with zeroed parity and supply each data index once, in any order.
    /// Every call adds its contribution, including index zero. Only Classic
    /// codecs support this operation. All writable parity lengths are checked
    /// before the first write. Up to 64 destination views are kept inline.
    pub fn encode_idx<U: AsRef<[F::Elem]> + AsMut<[F::Elem]>>(
        &self,
        i_data: usize,
        data: &[F::Elem],
        parity: &mut [U],
    ) -> Result<(), Error> {
        if self.is_leopard_family() {
            return Err(Error::UnsupportedCodecFamily);
        }
        check_slice_index!(data => self, i_data);
        check_piece_count!(parity => self, parity);
        let shard_len = parity[0].as_ref().len();
        if shard_len == 0 {
            return Err(Error::EmptyShard);
        }
        if data.len() != shard_len || parity[1..].iter().any(|p| p.as_ref().len() != shard_len) {
            return Err(Error::IncorrectShardSize);
        }
        let mut outputs = SmallVec::new();
        Self::collect_incremental_outputs(parity, shard_len, &mut outputs)?;
        let outputs = outputs.as_mut_slice();

        // Reuse each input chunk while it is hot across the parity rows.
        let rows = self.get_parity_rows();
        let chunk_len = self.code_chunk_len(data.len());
        for (chunk, input) in data.chunks(chunk_len).enumerate() {
            let start = chunk * chunk_len;
            let end = start + input.len();
            for (row, output) in outputs.iter_mut().enumerate() {
                F::mul_slice_add(rows.get_row(row)[i_data], input, &mut output[start..end]);
            }
        }
        Ok(())
    }

    // In-place encoding and verification share one count and length check.
    // Reject invalid Leopard lengths before reserving parity scratch.
    #[inline]
    pub(crate) fn validated_shard_len<T: AsRef<[F::Elem]>>(
        &self,
        slices: &[T],
    ) -> Result<usize, Error> {
        check_piece_count!(all => self, slices);
        let shard_len = slices[0].as_ref().len();
        if shard_len == 0 {
            return Err(Error::EmptyShard);
        }
        let rest = &slices[1..];
        let mismatch = |shard: &T| shard.as_ref().len() != shard_len;
        // A fixed trip count lets LLVM unroll the five remaining checks for
        // 4+2 stripes. Keep the same read order and stop at the first error.
        let invalid = if let Ok(five) = <&[T; 5]>::try_from(rest) {
            five.iter().any(mismatch)
        } else {
            rest.iter().any(mismatch)
        };
        if invalid {
            return Err(Error::IncorrectShardSize);
        }
        if self.is_leopard_family() {
            leopard::validate_leopard_shard_len(shard_len)?;
        }
        Ok(shard_len)
    }

    /// Encode data shards in-place, filling parity shards.
    ///
    /// The first `data_shard_count` slices are data (read-only), the rest are parity (written).
    pub fn encode<T, U>(&self, mut shards: T) -> Result<(), Error>
    where
        T: AsRef<[U]> + AsMut<[U]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    {
        let slices: &mut [U] = shards.as_mut();

        self.validated_shard_len(slices)?;
        let (input, output) = slices.split_at_mut(self.data_shard_count());
        self.encode_sep_validated(input, output)
    }

    /// Encode from separate data and parity slices.
    pub fn encode_sep<T: AsRef<[F::Elem]>, U: AsRef<[F::Elem]> + AsMut<[F::Elem]>>(
        &self,
        data: &[T],
        parity: &mut [U],
    ) -> Result<(), Error> {
        check_piece_count!(data => self, data);
        check_piece_count!(parity => self, parity);
        check_slices!(multi => data, multi => parity);
        self.encode_sep_validated(data, parity)
    }

    #[inline]
    pub(super) fn encode_sep_validated<T, U>(
        &self,
        data: &[T],
        parity: &mut [U],
    ) -> Result<(), Error>
    where
        T: AsRef<[F::Elem]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    {
        if self.is_leopard_gf8_family() {
            return self.encode_leopard_gf8_sep(data, parity);
        }
        if self.is_leopard_gf16_family() {
            return self.encode_leopard_gf16_sep(data, parity);
        }

        if self.fast_one_parity_enabled() {
            self.encode_fast_one_parity(data, parity);
            return Ok(());
        }

        let first = data[0].as_ref();
        let shard_len = first.len();
        if self.parity_shard_count() == 1
            && self.data_shard_count() == 1
            && shard_len <= CODE_SLICE_MIN_CHUNK_BYTES
            && self.get_parity_rows().get_row(0)[0] == F::one()
        {
            #[cfg(feature = "std")]
            self.runtime_profile_metrics
                .record_code_some(false, shard_len, 1, 1, shard_len);
            parity[0].as_mut().copy_from_slice(first);
            return Ok(());
        }
        if (!cfg!(all(rse_x86_avx512, not(rse_x86_avx2)))
            || shard_len >= AVX512_CODEGEN_MIN_SHARD_BYTES)
            && let Some(result) =
                self.try_native_encode(data, parity, shard_len, NativeEncodeExecution::Serial)
        {
            return result.map(|_| ());
        }

        let parity_rows = self.get_parity_rows();
        self.code_some_slices(&parity_rows, data, parity);

        Ok(())
    }

    pub(crate) fn encode_leopard_gf8_sep<
        T: AsRef<[F::Elem]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    >(
        &self,
        data: &[T],
        parity: &mut [U],
    ) -> Result<(), Error> {
        self.encode_leopard_sep_inner(data, parity, leopard::leopard_gf8_encode)
    }

    pub(crate) fn encode_leopard_gf16_sep<
        T: AsRef<[F::Elem]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    >(
        &self,
        data: &[T],
        parity: &mut [U],
    ) -> Result<(), Error> {
        self.encode_leopard_sep_inner(data, parity, leopard::leopard_gf16_encode)
    }

    #[cfg(feature = "std")]
    pub(crate) fn encode_leopard_gf16_sep_par<T, U>(
        &self,
        data: &[T],
        parity: &mut [U],
    ) -> Result<(), Error>
    where
        T: AsRef<[F::Elem]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    {
        self.encode_leopard_sep_inner(data, parity, |_, _, data, parity| {
            leopard::leopard_gf16_encode_par(data, parity, self.options.leopard_parallelism)
        })
    }

    #[allow(clippy::type_complexity)]
    pub(super) fn encode_leopard_sep_inner<
        T: AsRef<[F::Elem]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    >(
        &self,
        data: &[T],
        parity: &mut [U],
        encode_fn: impl FnOnce(usize, usize, &[&[u8]], &mut [&mut [u8]]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let shard_len = data.first().ok_or(Error::TooFewDataShards)?.as_ref().len();
        let mut shards = LeopardByteShardViews::prepare::<F, _, _>(data, parity, shard_len)?;
        encode_fn(
            self.data_shard_count(),
            self.parity_shard_count(),
            &shards.data,
            &mut shards.parity,
        )
    }

    /// Incrementally update parity shards when some data shards change.
    ///
    /// `old_data` contains the previous data shards; `new_data` contains `Some(new)` for
    /// changed shards and `None` for unchanged ones. Not supported for Leopard families.
    /// All shard counts and lengths are validated before modifying parity, even
    /// when no shard changed. Before applying changes, the writable parity
    /// views are checked and retained across chunks, with up to 64 views inline.
    /// Delta scratch is bounded by the serial encoding
    /// chunk size and reused across changed shards. In the general matrix path,
    /// identical chunks need no parity arithmetic. Equal leading and trailing
    /// blocks of 256 elements are skipped within changed chunks. Single-parity
    /// fast mode retains its direct, scratch-free XOR path.
    pub fn update<T, U>(
        &self,
        old_data: &[T],
        new_data: &[Option<T>],
        parity: &mut [U],
    ) -> Result<(), Error>
    where
        T: AsRef<[F::Elem]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    {
        if self.is_leopard_gf8_family() || self.is_leopard_gf16_family() {
            return Err(Error::UnsupportedCodecFamily);
        }
        check_piece_count!(data => self, old_data);
        check_piece_count!(parity => self, parity);

        check_piece_count!(data => self, new_data);

        check_slices!(multi => old_data, multi => parity);

        let shard_len = old_data[0].as_ref().len();
        if shard_len == 0 {
            return Err(Error::EmptyShard);
        }
        // Keep the views we validate. A second AsRef call can expose a
        // different length, silently truncating a zipped delta computation.
        let chunk_len = self.code_chunk_len(shard_len);
        let mut changes = SmallVec::<ShardChange<'_, F::Elem>, 16>::new();
        for (index, new) in new_data.iter().enumerate() {
            let Some(new) = new else { continue };
            let old = old_data[index].as_ref();
            let new = new.as_ref();
            if old.len() != shard_len || new.len() != shard_len {
                return Err(Error::IncorrectShardSize);
            }
            // Check single chunks here so a no-op needs no destination views.
            // Larger shards are compared one chunk at a time below.
            if shard_len != chunk_len || old != new {
                changes.push(ShardChange { index, old, new });
            }
        }
        if changes.is_empty() {
            return Ok(());
        }

        let mut outputs = SmallVec::new();
        Self::collect_incremental_outputs(parity, shard_len, &mut outputs)?;
        let outputs = outputs.as_mut_slice();
        if self.fast_one_parity_enabled() {
            for &ShardChange { old, new, .. } in &changes {
                for ((dst, old_byte), new_byte) in outputs[0].iter_mut().zip(old).zip(new) {
                    *dst = F::add(*dst, F::add(*old_byte, *new_byte));
                }
            }
            return Ok(());
        }

        // A single changed block needs neither chunk iteration nor trimming.
        // Keep the optional inline scratch in a separate, size-bounded frame.
        if shard_len <= 256 && core::mem::size_of::<F::Elem>() <= 3 {
            self.update_small_delta(&changes, outputs);
            return Ok(());
        }
        let matrix = self.encoding_format().matrix();
        let mut delta = Vec::new();

        for &ShardChange { index, old, new } in &changes {
            for (chunk_index, (old, new)) in
                old.chunks(chunk_len).zip(new.chunks(chunk_len)).enumerate()
            {
                if shard_len != chunk_len && old == new {
                    continue;
                }
                let Some(range) = changed_range(old, new) else {
                    continue;
                };
                let start = chunk_index * chunk_len + range.start;
                let (old, new) = (&old[range.clone()], &new[range]);
                // Grow only for the active changed range and reuse its capacity.
                // Clear also excludes stale elements when the next chunk is short.
                delta.clear();
                delta.reserve_exact(old.len());
                delta.extend(old.iter().zip(new).map(|(&old, &new)| F::add(old, new)));
                let end = start + delta.len();
                for (row, output) in outputs.iter_mut().enumerate() {
                    let coefficient = matrix.get(self.data_shard_count() + row, index);
                    F::mul_slice_add(coefficient, &delta, &mut output[start..end]);
                }
            }
        }

        Ok(())
    }

    #[inline(never)]
    fn update_small_delta(
        &self,
        changes: &[ShardChange<'_, F::Elem>],
        parity: &mut [&mut [F::Elem]],
    ) {
        let matrix = self.encoding_format().matrix();
        #[cfg(feature = "experimental-small-update")]
        let mut delta: SmallVec<F::Elem, 256> = SmallVec::new();
        #[cfg(not(feature = "experimental-small-update"))]
        let mut delta = Vec::with_capacity(changes[0].old.len());

        for &ShardChange { index, old, new } in changes {
            delta.clear();
            delta.extend(old.iter().zip(new).map(|(&old, &new)| F::add(old, new)));
            for (row, output) in parity.iter_mut().enumerate() {
                let coefficient = matrix.get(self.data_shard_count() + row, index);
                F::mul_slice_add(coefficient, &delta, output);
            }
        }
    }

    /// Parallel version of [`encode_sep`](Self::encode_sep).
    #[cfg(feature = "std")]
    pub fn encode_sep_par<T, U>(&self, data: &[T], parity: &mut [U]) -> Result<(), Error>
    where
        F::Elem: Send + Sync,
        T: AsRef<[F::Elem]> + Sync,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]> + Send,
    {
        check_piece_count!(data => self, data);
        check_piece_count!(parity => self, parity);
        check_slices!(multi => data, multi => parity);
        self.encode_sep_par_validated(data, parity, data[0].as_ref().len())
    }

    #[cfg(feature = "std")]
    #[inline]
    pub(super) fn encode_sep_par_validated<T, U>(
        &self,
        data: &[T],
        parity: &mut [U],
        shard_len: usize,
    ) -> Result<(), Error>
    where
        F::Elem: Send + Sync,
        T: AsRef<[F::Elem]> + Sync,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]> + Send,
    {
        if self.is_leopard_gf8_family() {
            return self.encode_leopard_gf8_sep(data, parity);
        }
        if self.is_leopard_gf16_family() {
            return self.encode_leopard_gf16_sep_par(data, parity);
        }

        if self.fast_one_parity_enabled() {
            self.encode_fast_one_parity_par(data, parity);
            return Ok(());
        }

        let decision = self.parallel_policy(shard_len, parity.len());
        self.encode_classic_matrix_with_decision(data, parity, shard_len, decision, 0)
    }

    #[cfg(feature = "std")]
    pub(super) fn encode_classic_matrix_with_decision<T, U>(
        &self,
        data: &[T],
        parity: &mut [U],
        shard_len: usize,
        decision: super::ParallelDecision,
        verified_prefix: usize,
    ) -> Result<(), Error>
    where
        F::Elem: Send + Sync,
        T: AsRef<[F::Elem]> + Sync,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]> + Send,
    {
        // GFNI row selection respects the active backend, including explicit
        // overrides. Table-based generated-kernel eligibility stays separate.
        #[cfg(all(feature = "experimental-parallel-multi-output", rse_x86_gfni))]
        if decision.use_parallel
            && shard_len >= 256 * 1024
            && (2..=4).contains(&decision.jobs)
            && F::ORDER == 256
            && crate::galois_8::parallel_gfni_encode_allowed()
            && let Some(kernel) = crate::galois_8::x86::gfni_rows::SelectedRowKernel::select(
                data.len(),
                parity.len(),
                shard_len,
            )
            && let Some(result) =
                self.try_gfni_encode_parallel(kernel, data, parity, shard_len, decision)
        {
            let chunk_len = result?;
            self.runtime_profile_metrics.record_code_some(
                true,
                shard_len,
                data.len(),
                parity.len(),
                chunk_len,
            );
            return Ok(());
        }
        if (!cfg!(all(rse_x86_avx512, not(rse_x86_avx2)))
            || shard_len >= AVX512_CODEGEN_MIN_SHARD_BYTES)
            && let Some(execution) = NativeEncodeExecution::for_parallel_decision(
                self.data_shard_count(),
                self.parity_shard_count(),
                // Keep the original eligibility at the 1 MiB NEON boundary.
                // Only the remaining byte views may be validated and executed.
                shard_len + verified_prefix,
                decision,
            )
            && let Some(result) = self.try_native_encode(data, parity, shard_len, execution)
        {
            let chunk_len = result?;
            if decision.use_parallel {
                self.runtime_profile_metrics.record_code_some(
                    true,
                    shard_len,
                    self.data_shard_count(),
                    self.parity_shard_count(),
                    chunk_len,
                );
            }
            return Ok(());
        }
        let parity_rows = self.get_parity_rows();
        if decision.use_parallel {
            self.code_some_slices_par_chunked_with_jobs(
                &parity_rows,
                data,
                parity,
                decision.chunk_len,
                decision.jobs,
            );
        } else {
            self.code_some_slices(&parity_rows, data, parity);
        }

        Ok(())
    }

    /// Parallel version of [`encode_single_sep`](Self::encode_single_sep).
    #[cfg(feature = "std")]
    pub fn encode_single_sep_par<U>(
        &self,
        i_data: usize,
        single_data: &[F::Elem],
        parity: &mut [U],
    ) -> Result<(), Error>
    where
        F::Elem: Send + Sync,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]> + Send,
    {
        if self.is_leopard_gf8_family() || self.is_leopard_gf16_family() {
            return Err(Error::UnsupportedCodecFamily);
        }
        check_slice_index!(data => self, i_data);
        check_piece_count!(parity => self, parity);
        check_slices!(multi => parity, single => single_data);

        let parity_rows = self.get_parity_rows();
        let decision = self.parallel_policy(single_data.len(), parity.len());
        if !decision.use_parallel {
            self.code_single_slice(&parity_rows, i_data, single_data, parity);
            return Ok(());
        }
        self.code_single_slice_par_chunked(
            &parity_rows,
            i_data,
            single_data,
            parity,
            decision.chunk_len,
            decision.jobs,
        );

        Ok(())
    }

    /// Auto-parallelizing version of [`encode_single_sep`](Self::encode_single_sep).
    ///
    /// Uses the parallel policy to choose between serial and parallel execution.
    #[cfg(feature = "std")]
    pub fn encode_single_sep_opt<U>(
        &self,
        i_data: usize,
        single_data: &[F::Elem],
        parity: &mut [U],
    ) -> Result<(), Error>
    where
        F::Elem: Send + Sync,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]> + Send,
    {
        self.encode_single_sep_par(i_data, single_data, parity)
    }

    /// Auto-parallelizing version of [`encode_single`](Self::encode_single).
    #[cfg(feature = "std")]
    pub fn encode_single_opt<T, U>(&self, i_data: usize, mut shards: T) -> Result<(), Error>
    where
        F::Elem: Send + Sync,
        T: AsRef<[U]> + AsMut<[U]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]> + Send,
    {
        if self.is_leopard_gf8_family() || self.is_leopard_gf16_family() {
            return Err(Error::UnsupportedCodecFamily);
        }
        let slices = shards.as_mut();

        check_slice_index!(data => self, i_data);
        check_piece_count!(all=> self, slices);
        check_slices!(multi => slices);

        let (mut_input, output) = slices.split_at_mut(self.data_shard_count());
        let input = mut_input[i_data].as_ref();
        self.encode_single_sep_par(i_data, input, output)
    }

    /// Parallel version of [`encode`](Self::encode).
    #[cfg(feature = "std")]
    pub fn encode_par<T, U>(&self, mut shards: T) -> Result<(), Error>
    where
        F::Elem: Send + Sync,
        T: AsRef<[U]> + AsMut<[U]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]> + Send + Sync,
    {
        let slices: &mut [U] = shards.as_mut();

        let shard_len = self.validated_shard_len(slices)?;
        let (input, output) = slices.split_at_mut(self.data_shard_count());
        self.encode_sep_par_validated(input, output, shard_len)
    }
}

#[cfg(test)]
mod byte_view_storage_tests {
    use super::alloc::vec;
    use super::{LeopardByteShardViews, NativeByteShardViews, PreparedNativeEncode};
    use crate::{Error, galois_8};

    #[test]
    fn native_metadata_budget_covers_every_generated_shape_without_spilling() {
        let prepared_bytes = core::mem::size_of::<PreparedNativeEncode<'static>>();
        assert!(
            prepared_bytes <= 512,
            "native prepared metadata uses {prepared_bytes} bytes"
        );
        for (data_count, parity_count) in [(10, 4), (12, 4), (8, 3), (8, 4), (6, 3), (4, 2)] {
            let data = vec![[0x31; 65]; data_count];
            let mut parity = vec![[0xa5; 65]; parity_count];
            let views =
                NativeByteShardViews::prepare::<galois_8::Field, _, _>(&data, &mut parity, 65)
                    .unwrap();
            assert!(!views.data.spilled());
            assert!(!views.parity.spilled());
            assert_eq!(
                (views.data.len(), views.parity.len()),
                (data_count, parity_count)
            );
            drop(views);
            assert!(data.iter().all(|shard| *shard == [0x31; 65]));
            assert!(parity.iter().all(|shard| *shard == [0xa5; 65]));
        }
    }

    #[test]
    fn leopard_keeps_wider_inline_views_without_writing_payload() {
        for parity_count in [16, 32] {
            let data = vec![[0x31; 64]; 32];
            let mut parity = vec![[0xa5; 64]; parity_count];
            let views =
                LeopardByteShardViews::prepare::<galois_8::Field, _, _>(&data, &mut parity, 64)
                    .unwrap();
            assert!(!views.data.spilled());
            assert!(!views.parity.spilled());
            assert_eq!((views.data.len(), views.parity.len()), (32, parity_count));
            drop(views);
            assert!(data.iter().all(|shard| *shard == [0x31; 64]));
            assert!(parity.iter().all(|shard| *shard == [0xa5; 64]));
        }
    }

    #[test]
    fn both_storage_sizes_reject_bad_lengths_before_writing() {
        for native in [false, true] {
            for short_data in [false, true] {
                let mut data = vec![vec![0x31; 65]; 2];
                let mut parity = vec![vec![0xa5; 65]; 2];
                if short_data {
                    data[1].pop();
                } else {
                    // Fail after an earlier mutable output view was prepared.
                    parity[1].pop();
                }
                let data_before = data.clone();
                let parity_before = parity.clone();
                let result = if native {
                    NativeByteShardViews::prepare::<galois_8::Field, _, _>(&data, &mut parity, 65)
                        .map(|_| ())
                } else {
                    LeopardByteShardViews::prepare::<galois_8::Field, _, _>(&data, &mut parity, 65)
                        .map(|_| ())
                };
                assert_eq!(result, Err(Error::IncorrectShardSize));
                assert_eq!(data, data_before);
                assert_eq!(parity, parity_before);
            }
        }
    }
}

#[cfg(all(
    test,
    feature = "std",
    any(rse_aarch64_neon, feature = "experimental-parallel-multi-output")
))]
mod parallel_codegen_tests {
    use super::split_native_encode_jobs;

    #[cfg(all(rse_aarch64_neon, not(feature = "experimental-parallel-multi-output")))]
    #[test]
    fn native_parallel_selection_preserves_the_measured_boundary() {
        for (data, parity, shard_len, jobs, eligible) in [
            (10, 4, 1024 * 1024, 2, true),
            (10, 4, 1024 * 1024, 4, true),
            (10, 4, 1024 * 1024, 5, false),
            (10, 4, 1024 * 1024, 33, false),
            (10, 4, 1024 * 1024 - 1, 4, false),
            (12, 4, 1024 * 1024, 4, false),
            (4, 2, 1024 * 1024, 4, false),
        ] {
            let decision = crate::ParallelDecision {
                use_parallel: true,
                jobs,
                chunk_len: 64 * 1024,
            };
            assert_eq!(
                super::NativeEncodeExecution::for_parallel_decision(
                    data, parity, shard_len, decision
                )
                .is_some(),
                eligible
            );
        }
    }

    #[cfg(feature = "experimental-parallel-multi-output")]
    #[test]
    fn experimental_parallel_selection_keeps_metadata_and_job_budgets() {
        for (data, parity, len, jobs, eligible) in [
            (4, 2, 256 * 1024, 2, true),
            (8, 3, 512 * 1024, 3, true),
            (12, 4, 1024 * 1024, 4, true),
            (4, 2, 256 * 1024 - 1, 2, false),
            (4, 2, 256 * 1024, 5, false),
            (4, 1, 256 * 1024, 2, false),
            (4, 5, 256 * 1024, 2, false),
            (13, 4, 256 * 1024, 2, false),
        ] {
            let decision = crate::ParallelDecision {
                use_parallel: true,
                jobs,
                chunk_len: 16 * 1024,
            };
            assert_eq!(
                super::NativeEncodeExecution::for_parallel_decision(data, parity, len, decision)
                    .is_some(),
                eligible,
                "data={data}, parity={parity}, len={len}, jobs={jobs}"
            );
        }
    }

    #[test]
    fn transposed_jobs_are_bounded_disjoint_and_cover_all_bytes() {
        for shard_len in [65, 1024, 262_145, 1_048_639] {
            for (output_count, budget) in [(2, 2), (2, 3), (3, 2), (3, 4), (4, 2), (4, 3), (4, 4)] {
                let mut parity = vec![vec![0_u8; shard_len]; output_count];
                let mut views: Vec<_> = parity.iter_mut().map(Vec::as_mut_slice).collect();
                let mut jobs = split_native_encode_jobs(&mut views, shard_len, budget);
                assert!(jobs.len() <= budget);
                assert!(!jobs.spilled());
                use rayon::prelude::*;
                use std::sync::atomic::{AtomicUsize, Ordering};
                let active = AtomicUsize::new(0);
                let peak = AtomicUsize::new(0);
                jobs.par_iter_mut().for_each(|job| {
                    let count = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(count, Ordering::SeqCst);
                    assert!(!job.outputs.spilled());
                    assert_eq!(job.start % 64, 0);
                    for output in &mut job.outputs {
                        for value in output.iter_mut() {
                            *value += 1;
                        }
                    }
                    active.fetch_sub(1, Ordering::SeqCst);
                });
                assert_eq!(active.load(Ordering::SeqCst), 0);
                assert!(peak.load(Ordering::SeqCst) <= budget);
                drop(jobs);
                assert!(parity.iter().flatten().all(|&value| value == 1));
            }
        }
    }
}

#[cfg(all(test, feature = "std"))]
mod borrowed_row_tests {
    use super::*;
    use crate::{CodecOptions, MatrixMode};

    // A non-native element width exercises generic fields without opting in to
    // the built-in byte or tower-field dispatch paths.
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
            Self::wrap(crate::galois_8::Field::add(a[0], b[0]))
        }

        fn mul(a: Self::Elem, b: Self::Elem) -> Self::Elem {
            Self::wrap(crate::galois_8::Field::mul(a[0], b[0]))
        }

        fn div(a: Self::Elem, b: Self::Elem) -> Self::Elem {
            Self::wrap(crate::galois_8::Field::div(a[0], b[0]))
        }

        fn exp(value: Self::Elem, n: usize) -> Self::Elem {
            Self::wrap(crate::galois_8::Field::exp(value[0], n))
        }

        fn zero() -> Self::Elem {
            Self::wrap(crate::galois_8::Field::zero())
        }

        fn one() -> Self::Elem {
            Self::wrap(crate::galois_8::Field::one())
        }

        fn nth_internal(n: usize) -> Self::Elem {
            Self::wrap(crate::galois_8::Field::nth_internal(n))
        }
    }

    #[test]
    fn large_fast_single_parity_uses_field_add_without_byte_views() {
        let codec = ReedSolomon::<ThreeByteField>::with_options(
            4,
            1,
            CodecOptions::builder().fast_one_parity(true).build(),
        )
        .unwrap();
        let len = CODE_SLICE_LARGE_CHUNK_BYTES + 13;
        let data: Vec<Vec<_>> = (0..4)
            .map(|row| {
                (0..len)
                    .map(|byte| ThreeByteField::wrap((row * 57 + byte * 13 + row * byte / 3) as u8))
                    .collect()
            })
            .collect();
        let mut parity = [vec![ThreeByteField::zero(); len]];
        codec.encode_sep(&data, &mut parity).unwrap();
        let expected = (0..len).map(|index| {
            data.iter().fold(ThreeByteField::zero(), |sum, shard| {
                ThreeByteField::add(sum, shard[index])
            })
        });
        assert!(parity[0].iter().copied().eq(expected));
    }

    #[test]
    fn few_parallel_outputs_match_scalar_with_unaligned_slices_and_tails() {
        fn check<F: Field>()
        where
            F::Elem: Send + Sync,
        {
            for parity_count in [1, 2, 3] {
                let codec = ReedSolomon::<F>::new(4, parity_count).unwrap();
                let matrix = codec.encoding_format().matrix();
                for len in [65, 129, 1009] {
                    let data: Vec<Vec<F::Elem>> = (0..4)
                        .map(|row| {
                            (0..len)
                                .map(|at| F::nth((row * 71 + at * 19 + 1) % F::ORDER))
                                .collect()
                        })
                        .collect();
                    let mut expected = vec![vec![F::zero(); len]; parity_count];
                    for (row, output) in expected.iter_mut().enumerate() {
                        let coefficients = matrix.get_row(4 + row);
                        for (at, value) in output.iter_mut().enumerate() {
                            for (column, input) in data.iter().enumerate() {
                                *value = F::add(*value, F::mul(coefficients[column], input[at]));
                            }
                        }
                    }
                    for jobs in [1, 2, 3, 4, 8] {
                        for chunk_len in [63, 64, 65, 257] {
                            let mut guarded = vec![vec![F::one(); len + 2]; parity_count];
                            let mut outputs: Vec<&mut [F::Elem]> =
                                guarded.iter_mut().map(|row| &mut row[1..len + 1]).collect();
                            codec.code_some_slices_par_chunked_with_jobs(
                                &codec.get_parity_rows(),
                                &data,
                                &mut outputs,
                                chunk_len,
                                jobs,
                            );
                            for (row, output) in guarded.iter().enumerate() {
                                assert_eq!(output[0], F::one());
                                assert_eq!(output[len + 1], F::one());
                                assert_eq!(
                                    &output[1..len + 1],
                                    expected[row],
                                    "len={len}, chunk={chunk_len}, jobs={jobs}, row={row}"
                                );
                            }
                        }
                    }
                }
            }
        }

        rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap()
            .install(|| {
                check::<crate::galois_8::Field>();
                check::<crate::galois_16::Field>();
                check::<ThreeByteField>();
            });
    }

    #[test]
    fn borrowed_ranges_and_decode_views_match_scalar_bytes_in_serial_and_parallel() {
        fn check<F: Field>()
        where
            F::Elem: Send + Sync,
        {
            for mode in [
                MatrixMode::Vandermonde,
                MatrixMode::Cauchy,
                MatrixMode::JerasureLike,
            ] {
                let codec = ReedSolomon::<F>::with_options(
                    4,
                    33,
                    CodecOptions::builder().matrix_mode(mode).build(),
                )
                .unwrap();
                let data: Vec<Vec<F::Elem>> = (0..4)
                    .map(|row| {
                        (0..65)
                            .map(|at| F::nth((row * 71 + at * 19) % F::ORDER))
                            .collect()
                    })
                    .collect();
                let matrix = codec.encoding_format().matrix();
                let reference_rows: Vec<_> = (4..37).map(|row| matrix.get_row(row)).collect();
                let mut expected = vec![vec![F::zero(); 65]; 33];
                for (row, output) in expected.iter_mut().enumerate() {
                    for (at, value) in output.iter_mut().enumerate() {
                        for (column, input) in data.iter().enumerate() {
                            *value = F::add(*value, F::mul(reference_rows[row][column], input[at]));
                        }
                    }
                }
                for parallel in [false, true] {
                    let mut from_range = vec![vec![F::zero(); 65]; 33];
                    let mut from_views = from_range.clone();
                    if parallel {
                        codec.code_some_slices_par_chunked_with_jobs(
                            &codec.get_parity_rows(),
                            &data,
                            &mut from_range,
                            17,
                            2,
                        );
                        codec.code_some_slices_par_chunked_with_jobs(
                            reference_rows.as_slice(),
                            &data,
                            &mut from_views,
                            17,
                            2,
                        );
                    } else {
                        codec.code_some_slices(&codec.get_parity_rows(), &data, &mut from_range);
                        codec.code_some_slices(reference_rows.as_slice(), &data, &mut from_views);
                    }
                    assert_eq!(from_range, expected);
                    assert_eq!(from_views, expected);
                }
            }
        }
        rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .build()
            .unwrap()
            .install(|| {
                check::<crate::galois_8::Field>();
                check::<crate::galois_16::Field>();
            });
    }
}
