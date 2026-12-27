extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;

use smallvec::SmallVec;

use super::decode_matrix::DecodeMatrix;
use super::leopard::DecodeOutput;
#[cfg(feature = "std")]
use super::recovery_plan::ClassicReconstructRows;
use super::{ClassicReconstructPlan, ReconstructWorkspace, ReconstructionGoal};
use crate::errors::Error;
use crate::{Field, ReconstructShard};

#[cfg(feature = "std")]
pub(crate) const SHORT_OPTION_RECOVERY_MAX_SHARD_BYTES: usize = 256;

#[cfg(all(feature = "std", target_arch = "x86_64"))]
const LEOPARD_INLINE_RECOVERY_BYTES: usize = 2048;

#[cfg(feature = "std")]
const LEOPARD_STAGING_CACHE_BYTES: usize = 128 * 1024;

#[cfg(feature = "std")]
std::thread_local! {
    static LEOPARD_STAGING_CACHE: core::cell::Cell<Vec<u8>> =
        const { core::cell::Cell::new(Vec::new()) };
}

// Own the buffer across decode and publication so user-defined shard methods
// can perform a nested reconstruction without borrowing the thread cache.
struct LeopardStaging(Vec<u8>);

impl LeopardStaging {
    fn new(len: usize) -> Self {
        #[cfg(feature = "std")]
        if len <= LEOPARD_STAGING_CACHE_BYTES
            && let Ok(mut bytes) = LEOPARD_STAGING_CACHE.try_with(core::cell::Cell::take)
            && bytes.capacity() >= len
        {
            bytes.clear();
            bytes.resize(len, 0);
            return Self(bytes);
        }
        Self(vec![0; len])
    }
}

#[cfg(feature = "std")]
impl Drop for LeopardStaging {
    fn drop(&mut self) {
        if self.0.capacity() > LEOPARD_STAGING_CACHE_BYTES {
            return;
        }
        let _ = LEOPARD_STAGING_CACHE.try_with(|cache| {
            let mut retained = cache.take();
            if retained.capacity() < self.0.capacity() {
                core::mem::swap(&mut retained, &mut self.0);
            }
            cache.set(retained);
        });
    }
}

// Keep publication and its error ordering identical for both stack layouts.
#[cfg(all(feature = "std", target_arch = "x86_64"))]
macro_rules! publish_leopard_staged_shard {
    ($field:ident, $shard:ident, $bytes:ident, $shard_len:ident) => {{
        let data = match $shard.get_or_initialize($shard_len) {
            Ok(data) | Err(Ok(data)) => data,
            Err(Err(error)) => return Err(error),
        };
        if data.len() != $shard_len {
            return Err(Error::IncorrectShardSize);
        }
        let destination = $field::as_gf8_slice_mut(data).ok_or(Error::UnsupportedCodecFamily)?;
        if destination.len() != $shard_len {
            return Err(Error::IncorrectShardSize);
        }
        destination.copy_from_slice($bytes);
    }};
}

#[cfg(feature = "std")]
impl ReedSolomon<crate::galois_8::Field> {
    #[inline]
    pub(crate) fn try_complete_short_option_recovery(
        &self,
        shards: &[Option<Vec<u8>>],
        data_only: bool,
    ) -> bool {
        if let [Some(first), rest @ ..] = shards
            && (1..=SHORT_OPTION_RECOVERY_MAX_SHARD_BYTES).contains(&first.len())
            && shards.len() == self.total_shard_count()
            && rest.iter().all(|shard| {
                shard
                    .as_ref()
                    .is_some_and(|shard| shard.len() == first.len())
            })
        {
            self.runtime_profile_metrics
                .record_reconstruct(data_only, 0, 0, true);
            return true;
        }
        false
    }

    /// Restore a single missing shard from validated Classic XOR inputs.
    #[inline(never)]
    pub(crate) fn execute_short_option_recovery<'a>(
        &self,
        destination: &mut Option<Vec<u8>>,
        mut survivors: impl Iterator<Item = &'a Option<Vec<u8>>>,
        data: bool,
        data_only: bool,
    ) {
        use super::leopard_gf16::ops::xor_fixed_shards;

        let first = survivors.next().unwrap().as_deref().unwrap();
        let rest = survivors.map(|shard| shard.as_deref().unwrap());
        let output = match first.len() {
            64 => xor_fixed_shards::<64>(first, rest, 0).to_vec(),
            128 => xor_fixed_shards::<128>(first, rest, 0).to_vec(),
            #[cfg(target_arch = "aarch64")]
            256 => xor_fixed_shards::<256>(first, rest, 0).to_vec(),
            _ => {
                let mut output = first.to_vec();
                for input in rest {
                    for (dst, src) in output.iter_mut().zip(input) {
                        *dst ^= *src;
                    }
                }
                output
            }
        };
        let shard_len = output.len();
        *destination = Some(output);
        self.runtime_profile_metrics.record_reconstruct(
            data_only,
            usize::from(data),
            usize::from(!data),
            false,
        );
        if data {
            self.runtime_profile_metrics
                .record_reconstruct_data_stage(shard_len, 1);
        } else {
            self.runtime_profile_metrics
                .record_reconstruct_parity_stage(shard_len, 1);
        }
        self.runtime_profile_metrics.record_code_some(
            false,
            shard_len,
            self.data_shard_count(),
            1,
            shard_len,
        );
    }

    #[inline(never)]
    pub(crate) fn execute_short_option_plan(
        &self,
        shards: &mut [Option<Vec<u8>>],
        plan: &ClassicReconstructPlan<crate::galois_8::Field>,
    ) -> Result<(), crate::Error> {
        if plan.shape.shard_len > SHORT_OPTION_RECOVERY_MAX_SHARD_BYTES {
            return self.execute_classic_plan_serial(shards, plan);
        }
        // A validated single-parity plan with outputs selects one erasure.
        let missing = plan
            .data_targets()
            .first()
            .or_else(|| plan.parity_targets().first())
            .copied()
            .unwrap();
        self.execute_short_option_erasure(shards, missing, plan.data_only());
        Ok(())
    }

    #[inline]
    pub(crate) fn execute_short_option_erasure(
        &self,
        shards: &mut [Option<Vec<u8>>],
        missing: usize,
        data_only: bool,
    ) {
        let (before, tail) = shards.split_at_mut(missing);
        let (destination, after) = tail.split_first_mut().unwrap();
        self.execute_short_option_recovery(
            destination,
            before.iter().chain(after.iter()),
            missing < self.data_shard_count(),
            data_only,
        );
    }

    #[inline]
    pub(crate) fn execute_gf8_option_plan_with_policy(
        &self,
        shards: &mut [Option<Vec<u8>>],
        plan: &ClassicReconstructPlan<crate::galois_8::Field>,
        data_policy: ParallelPolicy,
        parity_policy: ParallelPolicy,
    ) -> Result<(), Error> {
        if !plan.has_outputs() {
            self.runtime_profile_metrics.record_reconstruct(
                plan.data_only(),
                0,
                0,
                plan.shape.invalid_indices.is_empty(),
            );
            return Ok(());
        }

        if self.fast_one_parity_enabled() {
            let policy = if plan.data_targets().is_empty() {
                parity_policy
            } else {
                data_policy
            };
            let decision = policy.decide_for_elements(
                plan.shape.shard_len,
                1,
                self.data_shard_count(),
                1,
                self.policy_cache.available_parallelism,
            );
            if !decision.use_parallel {
                self.runtime_profile_metrics
                    .record_parallel_policy(decision);
                return self.execute_short_option_plan(shards, plan);
            }
        }
        self.execute_classic_plan_parallel(shards, plan, data_policy, parity_policy)
    }

    // Concrete Vec destinations cannot reject initialization. Keep the generic
    // ReconstructShard path unchanged, including its sequential publication
    // behavior for fallible user-defined containers.
    pub(crate) fn reconstruct_leopard_option_direct(
        &self,
        shards: &mut [Option<Vec<u8>>],
        required: impl Fn(usize) -> bool,
    ) -> Result<(), Error> {
        self.reconstruct_leopard_option_direct_with(shards, required, |present, outputs, inputs| {
            if self.is_leopard_gf8_family() {
                super::leopard_gf8::reconstruct_with_tables_with_options(
                    present,
                    outputs,
                    inputs,
                    self.data_shard_count(),
                    self.parity_shard_count(),
                    self.options.leopard_parallelism,
                )
            } else {
                super::leopard::leopard_gf16_reconstruct(
                    present,
                    outputs,
                    inputs,
                    self.data_shard_count(),
                    self.parity_shard_count(),
                    self.options.leopard_parallelism,
                )
            }
        })
    }

    fn reconstruct_leopard_option_direct_with(
        &self,
        shards: &mut [Option<Vec<u8>>],
        required: impl Fn(usize) -> bool,
        decode: impl FnOnce(&[bool], &mut [DecodeOutput<'_>], &[Option<&[u8]>]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let Some((len, requested_outputs)) =
            self.validate_leopard_reconstruction(shards, &required)?
        else {
            return Ok(());
        };
        let present: SmallVec<bool, 32> = shards.iter().map(Option::is_some).collect();
        // Decode used to happen before any Option was published. Restore that
        // state on both returned errors and unwinding, including partial writes.
        struct Rollback<'a, R: Fn(usize) -> bool> {
            shards: &'a mut [Option<Vec<u8>>],
            present: &'a [bool],
            required: &'a R,
            committed: bool,
        }
        impl<R: Fn(usize) -> bool> Drop for Rollback<'_, R> {
            fn drop(&mut self) {
                if !self.committed {
                    for (index, shard) in self.shards.iter_mut().enumerate() {
                        if !self.present[index] && (self.required)(index) {
                            *shard = None;
                        }
                    }
                }
            }
        }
        let mut rollback = Rollback {
            shards,
            present: &present,
            required: &required,
            committed: false,
        };
        for (index, shard) in rollback.shards.iter_mut().enumerate() {
            if !present[index] && required(index) {
                *shard = Some(vec![0; len]);
            }
        }
        let mut inputs: SmallVec<Option<&[u8]>, 32> =
            SmallVec::with_capacity(rollback.shards.len());
        let mut outputs: SmallVec<DecodeOutput<'_>, 32> =
            SmallVec::with_capacity(requested_outputs);
        for (index, shard) in rollback.shards.iter_mut().enumerate() {
            if present[index] {
                inputs.push(shard.as_deref());
            } else {
                inputs.push(None);
                if let Some(output) = shard.as_deref_mut() {
                    outputs.push((index, output));
                }
            }
        }
        let result = decode(&present, &mut outputs, &inputs);
        drop(outputs);
        drop(inputs);
        rollback.committed = result.is_ok();
        result
    }
}

#[cfg(feature = "std")]
use std::sync::atomic::Ordering;

#[cfg(not(feature = "std"))]
use super::ReedSolomon;
#[cfg(feature = "std")]
use super::{ParallelPolicy, ReedSolomon};

/// Validate native decoder buffers before any FFT work or output mutation.
/// Each output identifies a requested missing shard. Unrequested erasures
/// remain in the presence mask.
pub(super) fn validate_leopard_decode_buffers(
    present: &[bool],
    outputs: &[DecodeOutput<'_>],
    input_data: &[Option<&[u8]>],
    data_shards: usize,
    parity_shards: usize,
) -> Result<usize, Error> {
    if data_shards == 0 {
        return Err(Error::TooFewDataShards);
    }
    if parity_shards == 0 {
        return Err(Error::TooFewParityShards);
    }
    let total = data_shards
        .checked_add(parity_shards)
        .ok_or(Error::TooManyShards)?;
    if present.len() != total || input_data.len() != total {
        return Err(Error::IncorrectShardSize);
    }
    let mut shard_size = None;
    let mut number_present = 0;
    for (is_present, input) in present.iter().zip(input_data) {
        if *is_present {
            let data = input.ok_or(Error::TooFewShardsPresent)?;
            if data.is_empty() {
                return Err(Error::EmptyShard);
            }
            if !data.len().is_multiple_of(64) || shard_size.is_some_and(|len| len != data.len()) {
                return Err(Error::IncorrectShardSize);
            }
            shard_size = Some(data.len());
            number_present += 1;
        }
    }
    if number_present < data_shards {
        return Err(Error::TooFewShardsPresent);
    }
    let shard_size = shard_size.ok_or(Error::TooFewShardsPresent)?;
    let mut previous = None;
    for (index, output) in outputs {
        if present.get(*index) != Some(&false) || previous.is_some_and(|p| p >= *index) {
            return Err(Error::InvalidShardFlags);
        }
        if output.len() != shard_size {
            return Err(Error::IncorrectShardSize);
        }
        previous = Some(*index);
    }
    Ok(shard_size)
}

impl<F: Field> ReedSolomon<F> {
    #[cfg(feature = "std")]
    pub(crate) fn code_some_slices_with_policy_raw(
        &self,
        matrix_rows: &(impl crate::matrix::MatrixRows<F::Elem> + Sync + ?Sized),
        inputs: &[&[F::Elem]],
        outputs: &mut [&mut [F::Elem]],
        policy: ParallelPolicy,
    ) where
        F::Elem: Send + Sync,
    {
        let shard_len = inputs.first().map(|input| input.len()).unwrap_or(0);
        if shard_len == 0 {
            return;
        }

        let decision = policy.decide_for_elements(
            shard_len,
            core::mem::size_of::<F::Elem>(),
            self.data_shard_count(),
            outputs.len(),
            self.policy_cache.available_parallelism,
        );
        self.runtime_profile_metrics
            .record_parallel_policy(decision);
        if !decision.use_parallel {
            self.code_classic_recovery_serial(matrix_rows, inputs, outputs);
            return;
        }
        if self.fast_one_parity_enabled()
            && outputs.len() == 1
            && let Some(group_len) =
                Self::try_code_parallel_blocked_xor(inputs, outputs, shard_len, || {
                    Self::blocked_xor_group_len(shard_len, decision.jobs)
                })
        {
            self.runtime_profile_metrics.record_code_some(
                true,
                shard_len,
                inputs.len(),
                1,
                group_len,
            );
            return;
        }
        self.code_some_slices_par_chunked_with_jobs(
            matrix_rows,
            inputs,
            outputs,
            decision.chunk_len,
            decision.jobs,
        );
    }

    #[cfg(feature = "std")]
    pub(crate) fn execute_classic_plan_parallel(
        &self,
        shards: &mut [Option<Vec<F::Elem>>],
        plan: &ClassicReconstructPlan<F>,
        data_policy: ParallelPolicy,
        parity_policy: ParallelPolicy,
    ) -> Result<(), Error>
    where
        F::Elem: Send + Sync,
    {
        self.execute_classic_option_plan_bulk(shards, plan, |data_stage, rows, inputs, outputs| {
            self.code_some_slices_with_policy_raw(
                rows,
                inputs,
                outputs,
                if data_stage {
                    data_policy
                } else {
                    parity_policy
                },
            );
        })
    }

    #[cfg(feature = "std")]
    pub(crate) fn execute_classic_option_plan_serial(
        &self,
        shards: &mut [Option<Vec<F::Elem>>],
        plan: &ClassicReconstructPlan<F>,
    ) -> Result<(), Error> {
        self.execute_classic_option_plan_bulk(shards, plan, |_, rows, inputs, outputs| {
            self.code_classic_recovery_serial(rows, inputs, outputs);
        })
    }

    fn code_classic_recovery_serial(
        &self,
        rows: &(impl crate::matrix::MatrixRows<F::Elem> + ?Sized),
        inputs: &[&[F::Elem]],
        outputs: &mut [&mut [F::Elem]],
    ) {
        // With one all-ones parity row over GF(2^8), every recovered shard
        // is the XOR of the surviving data and parity shards.
        if self.fast_one_parity_enabled() && outputs.len() == 1 {
            let shard_len = inputs[0].len();
            let short = F::ORDER == 256
                && (64..=256).contains(&shard_len)
                && (4..=16).contains(&inputs.len());
            if short {
                self.encode_fast_one_parity(inputs, outputs);
            }
            if short || Self::try_code_blocked_xor(inputs, outputs, shard_len) {
                #[cfg(all(feature = "std", feature = "benchmark-metrics"))]
                self.runtime_profile_metrics.record_code_some(
                    false,
                    shard_len,
                    inputs.len(),
                    1,
                    shard_len,
                );
                return;
            }
        }
        // These stable views have already been checked by the recovery plan.
        // For one short output, borrow the row once and skip the chunk and
        // output adapters. Larger rows retain the scheduled kernels.
        #[cfg(any(rse_x86_avx2, rse_x86_avx512))]
        if F::ORDER == 256
            && let [output] = outputs
            && (cfg!(rse_x86_avx512) || (64..=256).contains(&output.len()))
            && output.len() <= super::CODE_SLICE_MIN_CHUNK_BYTES
            && (!cfg!(feature = "experimental-pr1-kernels") || output.len() < 128)
        {
            #[cfg(feature = "std")]
            self.runtime_profile_metrics.record_code_some(
                false,
                output.len(),
                inputs.len(),
                1,
                output.len(),
            );
            let row = rows.row(0);
            if (64..=256).contains(&output.len())
                && crate::galois_8::x86::try_recover_short::<F>(row, inputs, output).is_some()
            {
                return;
            }
            F::mul_slice(row[0], inputs[0], output);
            for (&coefficient, &input) in row[1..].iter().zip(&inputs[1..]) {
                F::mul_slice_add(coefficient, input, output);
            }
            return;
        }
        #[cfg(feature = "experimental-pr1-kernels")]
        self.code_reconstruction_slices(rows, inputs, outputs);
        #[cfg(not(feature = "experimental-pr1-kernels"))]
        self.code_some_slices(rows, inputs, outputs);
    }

    /// After all data outputs succeed, replace parity survivor views with the
    /// complete systematic input order. Surviving data is the sorted prefix of
    /// the selected inputs; merge backwards so unread prefix views stay intact.
    fn use_recovered_data<'a, T: AsRef<[F::Elem]>>(
        inputs: &mut [&'a [F::Elem]],
        data_targets: &[usize],
        recovered_data: &'a [T],
    ) {
        debug_assert_eq!(data_targets.len(), recovered_data.len());
        let mut existing = inputs.len() - data_targets.len();
        let mut recovered = data_targets.len();
        for index in (0..inputs.len()).rev() {
            inputs[index] = if recovered != 0 && data_targets[recovered - 1] == index {
                recovered -= 1;
                recovered_data[recovered].as_ref()
            } else {
                existing -= 1;
                inputs[existing]
            };
        }
    }

    fn reconstruct_classic_output<T: ReconstructShard<F>>(
        destination: &mut T,
        shard_len: usize,
        compute: impl FnOnce(&mut [F::Elem]),
    ) -> Result<&[F::Elem], Error> {
        let output = match destination.get_or_initialize(shard_len) {
            Ok(output) | Err(Ok(output)) => output,
            Err(Err(error)) => return Err(error),
        };
        if output.len() != shard_len {
            return Err(Error::IncorrectShardSize);
        }
        compute(output);
        Ok(output)
    }

    pub(crate) fn execute_classic_plan_serial<T: ReconstructShard<F>>(
        &self,
        shards: &mut [T],
        plan: &ClassicReconstructPlan<F>,
    ) -> Result<(), Error> {
        if self.fast_one_parity_enabled()
            && let [missing] = plan.shape.invalid_indices.as_slice()
            && plan.has_outputs()
        {
            return self.execute_classic_single_parity_plan(shards, plan, *missing);
        }
        self.execute_classic_plan_with(shards, plan, |_, row, inputs, output| {
            self.code_classic_recovery_serial(&[row], inputs, &mut [output]);
        })
    }

    fn execute_classic_plan_with<T: ReconstructShard<F>>(
        &self,
        shards: &mut [T],
        plan: &ClassicReconstructPlan<F>,
        mut compute: impl FnMut(bool, &[F::Elem], &[&[F::Elem]], &mut [F::Elem]),
    ) -> Result<(), Error> {
        #[cfg(feature = "std")]
        self.runtime_profile_metrics.record_reconstruct(
            plan.data_only(),
            plan.data_targets().len(),
            plan.parity_targets().len(),
            plan.shape.invalid_indices.is_empty(),
        );
        if !plan.has_outputs() {
            return Ok(());
        }
        let data_rows = plan.data_rows(self);
        let data_target_count = plan.data_targets().len();
        let parity_target_count = plan.parity_targets().len();
        let mut data_destinations: SmallVec<&mut T, 32> =
            SmallVec::with_capacity(data_target_count);
        let mut parity_destinations: SmallVec<&mut T, 32> =
            SmallVec::with_capacity(parity_target_count);
        // Only ordinary mixed recovery reads completed data outputs again.
        let recovered_capacity = if plan.direct_parity || parity_target_count == 0 {
            0
        } else {
            data_target_count
        };
        let mut recovered_data: SmallVec<&[F::Elem], 32> =
            SmallVec::with_capacity(recovered_capacity);
        // Drop the merged input views before the output owners they borrow.
        let mut inputs: SmallVec<&[F::Elem], 32> =
            SmallVec::with_capacity(plan.shape.valid_indices.len());
        // All three index lists are sorted and disjoint. Advance only the
        // matching slice, without buffering a separate lookahead per list.
        let mut survivors = plan.shape.valid_indices.as_slice();
        let mut data_targets = plan.data_targets();
        let mut parity_targets = plan.parity_targets();
        // The k distinct, ordered survivors end at or after data index k - 1.
        // Only requested parity can require visiting a later slot.
        let end = survivors
            .last()
            .max(parity_targets.last())
            .map_or(shards.len(), |&index| index + 1);
        for (index, shard) in shards[..end].iter_mut().enumerate() {
            if survivors.first() == Some(&index) {
                let input = shard.get().ok_or(Error::TooFewShardsPresent)?;
                if input.len() != plan.shape.shard_len {
                    return Err(Error::IncorrectShardSize);
                }
                inputs.push(input);
                survivors = &survivors[1..];
            } else if data_targets.first() == Some(&index) {
                data_destinations.push(shard);
                data_targets = &data_targets[1..];
            } else if parity_targets.first() == Some(&index) {
                parity_destinations.push(shard);
                parity_targets = &parity_targets[1..];
            }
        }
        // Generic destinations may reject their backing-buffer length. Finish
        // each initialized output before touching the next, so a later error
        // never leaves an earlier destination marked present with stale bytes.
        #[cfg(feature = "std")]
        if !data_destinations.is_empty() {
            self.runtime_profile_metrics
                .record_reconstruct_data_stage(plan.shape.shard_len, data_destinations.len());
        }
        let data_outputs = data_destinations
            .iter_mut()
            .zip(data_rows)
            .map(|(destination, row)| {
                Self::reconstruct_classic_output(
                    &mut **destination,
                    plan.shape.shard_len,
                    |output| compute(true, row, &inputs, output),
                )
            });
        if plan.direct_parity || parity_destinations.is_empty() {
            // Data-only and composed parity never read the recovered data again.
            // Consume the same checked executor without building a view list.
            for output in data_outputs {
                output?;
            }
        } else {
            // Ordinary mixed recovery uses restored data to encode parity.
            for output in data_outputs {
                recovered_data.push(output?);
            }
        }
        if parity_destinations.is_empty() {
            return Ok(());
        }
        #[cfg(feature = "std")]
        self.runtime_profile_metrics
            .record_reconstruct_parity_stage(plan.shape.shard_len, parity_destinations.len());
        if !plan.direct_parity && !recovered_data.is_empty() {
            Self::use_recovered_data(&mut inputs, plan.data_targets(), &recovered_data);
        }
        for (destination, row) in parity_destinations.iter_mut().zip(plan.parity_rows(self)) {
            Self::reconstruct_classic_output(&mut **destination, plan.shape.shard_len, |output| {
                compute(false, row, &inputs, output)
            })?;
        }
        Ok(())
    }

    #[inline(never)]
    fn execute_classic_single_parity_plan<T: ReconstructShard<F>>(
        &self,
        shards: &mut [T],
        plan: &ClassicReconstructPlan<F>,
        missing: usize,
    ) -> Result<(), Error> {
        #[cfg(feature = "std")]
        self.runtime_profile_metrics.record_reconstruct(
            plan.data_only(),
            plan.data_targets().len(),
            plan.parity_targets().len(),
            false,
        );
        let shard_len = plan.shape.shard_len;
        let (before, destination_and_after) = shards.split_at_mut(missing);
        let (destination, after) = destination_and_after.split_first_mut().unwrap();
        // The validated single-parity layout contains exactly one missing
        // shard. The two survivor ranges are already in coefficient order.
        let mut inputs: SmallVec<&[F::Elem], 32> =
            SmallVec::with_capacity(plan.shape.valid_indices.len());
        for shard in before.iter_mut().chain(after) {
            let input = shard.get().ok_or(Error::TooFewShardsPresent)?;
            if input.len() != shard_len {
                return Err(Error::IncorrectShardSize);
            }
            inputs.push(input);
        }

        let data_stage = missing < self.data_shard_count();
        let row = if data_stage {
            #[cfg(feature = "std")]
            self.runtime_profile_metrics
                .record_reconstruct_data_stage(shard_len, 1);
            plan.data_rows(self).next().unwrap()
        } else {
            #[cfg(feature = "std")]
            self.runtime_profile_metrics
                .record_reconstruct_parity_stage(shard_len, 1);
            plan.parity_rows(self).next().unwrap()
        };
        Self::reconstruct_classic_output(destination, shard_len, |output| {
            self.code_classic_recovery_serial(&[row], &inputs, &mut [output]);
        })?;
        Ok(())
    }

    #[cfg(feature = "std")]
    fn execute_classic_option_plan_bulk(
        &self,
        shards: &mut [Option<Vec<F::Elem>>],
        plan: &ClassicReconstructPlan<F>,
        mut compute: impl FnMut(
            bool,
            &ClassicReconstructRows<'_, F>,
            &[&[F::Elem]],
            &mut [&mut [F::Elem]],
        ),
    ) -> Result<(), Error> {
        #[cfg(feature = "std")]
        self.runtime_profile_metrics.record_reconstruct(
            plan.data_only(),
            plan.data_targets().len(),
            plan.parity_targets().len(),
            plan.shape.invalid_indices.is_empty(),
        );
        if !plan.has_outputs() {
            return Ok(());
        }
        let rows = plan.row_views(self);
        let data_target_count = plan.data_targets().len();
        let parity_target_count = plan.parity_targets().len();
        let (data_rows, parity_rows) = rows.split_at(data_target_count);
        // Composed rows execute as one data-then-parity stage. Collect those
        // disjoint views directly into its final table instead of extending a
        // second wide table after collection.
        let data_output_count = if plan.direct_parity {
            data_target_count + parity_target_count
        } else {
            data_target_count
        };
        let parity_output_count = if plan.direct_parity {
            0
        } else {
            parity_target_count
        };
        let mut data_outputs: SmallVec<&mut [F::Elem], 32> =
            SmallVec::with_capacity(data_output_count);
        let mut parity_outputs: SmallVec<&mut [F::Elem], 32> =
            SmallVec::with_capacity(parity_output_count);
        let mut inputs: SmallVec<&[F::Elem], 32> =
            SmallVec::with_capacity(plan.shape.valid_indices.len());
        let mut survivors = plan.shape.valid_indices.iter().copied().peekable();
        let mut data_targets = plan.data_targets().iter().copied().peekable();
        let mut parity_targets = plan.parity_targets().iter().copied().peekable();

        // Concrete Option<Vec<_>> destinations cannot reject initialization:
        // their new buffers have exactly the validated shard length. Keep the
        // fused bulk kernels here while generic fallible containers use the
        // per-output adapter above. Both borrow disjoint views without copying
        // present payloads or constructing raw pointers.
        for (index, shard) in shards.iter_mut().enumerate() {
            if survivors.peek() == Some(&index) {
                let input = shard.as_deref().ok_or(Error::TooFewShardsPresent)?;
                debug_assert_eq!(input.len(), plan.shape.shard_len);
                inputs.push(input);
                survivors.next();
            } else if data_targets.peek() == Some(&index) {
                let output = shard
                    .get_or_insert_with(|| vec![F::zero(); plan.shape.shard_len])
                    .as_mut_slice();
                debug_assert_eq!(output.len(), plan.shape.shard_len);
                data_outputs.push(output);
                data_targets.next();
            } else if parity_targets.peek() == Some(&index) {
                let output = shard
                    .get_or_insert_with(|| vec![F::zero(); plan.shape.shard_len])
                    .as_mut_slice();
                debug_assert_eq!(output.len(), plan.shape.shard_len);
                if plan.direct_parity {
                    data_outputs.push(output);
                } else {
                    parity_outputs.push(output);
                }
                parity_targets.next();
            }
        }
        if plan.direct_parity {
            #[cfg(feature = "std")]
            {
                if data_target_count != 0 {
                    self.runtime_profile_metrics
                        .record_reconstruct_data_stage(plan.shape.shard_len, data_target_count);
                }
                self.runtime_profile_metrics
                    .record_reconstruct_parity_stage(plan.shape.shard_len, parity_target_count);
            }
            compute(true, &rows, &inputs, &mut data_outputs);
            return Ok(());
        }
        if !data_outputs.is_empty() {
            #[cfg(feature = "std")]
            self.runtime_profile_metrics
                .record_reconstruct_data_stage(plan.shape.shard_len, data_outputs.len());
            compute(true, &data_rows, &inputs, &mut data_outputs);
        }
        if parity_outputs.is_empty() {
            return Ok(());
        }
        #[cfg(feature = "std")]
        self.runtime_profile_metrics
            .record_reconstruct_parity_stage(plan.shape.shard_len, parity_outputs.len());
        if !data_outputs.is_empty() {
            // Composed selective parity already returned above. Ordinary mixed
            // recovery can reuse the finished data outputs and survivor views.
            Self::use_recovered_data(&mut inputs, plan.data_targets(), &data_outputs);
        }
        compute(false, &parity_rows, &inputs, &mut parity_outputs);
        Ok(())
    }

    /// Prepare an owned plan for repeated full Classic reconstruction.
    ///
    /// The plan retains any required inverse even when the inversion cache is
    /// disabled or evicts its entry. It can be used with any [`ReconstructShard`] having
    /// the same missing pattern and length, including caller-owned
    /// [`crate::ShardSlot`] buffers. It does not borrow the input shards.
    /// Leopard families return [`Error::UnsupportedCodecFamily`].
    pub fn prepare_reconstruct_workspace<T: ReconstructShard<F>>(
        &self,
        shards: &[T],
    ) -> Result<ReconstructWorkspace<F>, Error> {
        self.prepare_reconstruct_workspace_with_goal(shards, ReconstructionGoal::All)
    }

    /// Prepare a Classic plan that restores missing data and leaves parity missing.
    ///
    /// All present lengths and the complete erasure layout are still validated.
    /// Reuse it with [`Self::reconstruct_with_workspace`] for the same layout.
    pub fn prepare_reconstruct_data_workspace<T: ReconstructShard<F>>(
        &self,
        shards: &[T],
    ) -> Result<ReconstructWorkspace<F>, Error> {
        self.prepare_reconstruct_workspace_with_goal(shards, ReconstructionGoal::Data)
    }

    /// Prepare a Classic plan for only the requested missing shards.
    ///
    /// Accepts a data-only or complete `required` mask, with the same validation
    /// order as [`Self::reconstruct_some`]. Requested targets and composed parity
    /// rows are owned by the plan, so the mask can be changed or dropped later.
    /// Unrequested erasures remain part of the validated input layout.
    ///
    /// ```
    /// use rustfs_erasure_codec::galois_8::ReedSolomon;
    /// let codec = ReedSolomon::new(4, 3)?;
    /// let mut shards = vec![vec![2u8; 65]; 7];
    /// codec.encode(&mut shards)?;
    /// let mut shards: Vec<_> = shards.into_iter().map(Some).collect();
    /// for index in [0, 1, 4] { shards[index] = None; }
    /// let mut required = vec![false; 7];
    /// required[4] = true;
    /// let plan = codec.prepare_reconstruct_some_workspace(&shards, &required)?;
    /// required.fill(false);
    /// codec.reconstruct_with_workspace(&mut shards, &plan)?;
    /// assert!(shards[0].is_none() && shards[1].is_none());
    /// assert!(shards[4].is_some());
    /// assert_eq!(plan.parity_targets(), &[4]);
    /// # Ok::<(), rustfs_erasure_codec::Error>(())
    /// ```
    pub fn prepare_reconstruct_some_workspace<T: ReconstructShard<F>>(
        &self,
        shards: &[T],
        required: &[bool],
    ) -> Result<ReconstructWorkspace<F>, Error> {
        if required.len() != self.data_shard_count() && required.len() != self.total_shard_count() {
            return Err(Error::InvalidShardFlags);
        }
        self.prepare_reconstruct_workspace_with_goal(shards, ReconstructionGoal::Required(required))
    }

    fn prepare_reconstruct_workspace_with_goal<T: ReconstructShard<F>>(
        &self,
        shards: &[T],
        goal: ReconstructionGoal<'_>,
    ) -> Result<ReconstructWorkspace<F>, Error> {
        check_piece_count!(all => self, shards);
        if self.is_leopard_family() {
            return Err(Error::UnsupportedCodecFamily);
        }
        let shape = self.classic_reconstruct_shape(shards.iter().map(ReconstructShard::len))?;
        Ok(ReconstructWorkspace {
            plan: self.prepare_classic_reconstruct_plan(shape, goal)?,
            format: self.encoding_format().clone(),
        })
    }

    /// Execute the missing-shard outputs selected by an owned Classic plan.
    ///
    /// Validates shard counts, effective format, every present length and the
    /// complete missing pattern before initializing any destination. Format
    /// mismatches return [`Error::InvalidCustomMatrix`]; a different missing
    /// pattern returns [`Error::InvalidShardFlags`]. Equivalent codecs may reuse
    /// the plan. The existing serial executor and fallible-output publication
    /// order are preserved; no inversion-cache lookup or plan rebuild runs here.
    ///
    /// ```
    /// use rustfs_erasure_codec::{galois_16::ReedSolomon, ShardSlot};
    /// let codec = ReedSolomon::new(4, 2)?;
    /// let mut shards = vec![vec![[3u8, 7]; 65]; 6];
    /// codec.encode(&mut shards)?;
    /// let mut slots: Vec<_> = shards.into_iter().map(ShardSlot::new_present).collect();
    /// slots[0].mark_missing();
    /// let workspace = codec.prepare_reconstruct_workspace(&slots)?;
    /// for _ in 0..3 {
    ///     slots[0].mark_missing();
    ///     codec.reconstruct_with_workspace(&mut slots, &workspace)?;
    /// }
    /// # Ok::<(), rustfs_erasure_codec::Error>(())
    /// ```
    pub fn reconstruct_with_workspace<T: ReconstructShard<F>>(
        &self,
        shards: &mut [T],
        workspace: &ReconstructWorkspace<F>,
    ) -> Result<(), Error> {
        self.validate_reconstruct_workspace(shards, workspace)?;
        self.execute_classic_plan_serial(shards, &workspace.plan)
    }

    /// Execute a prepared Classic plan with parallel work inside each output.
    ///
    /// Reuses the plan after the same format, length and missing-pattern checks
    /// as [`Self::reconstruct_with_workspace`]. Each destination is initialized
    /// and completed before the next is touched, preserving the serial API's
    /// publication order when a later container rejects initialization. Only
    /// element slices cross worker boundaries, so shard containers can remain
    /// local to the calling thread.
    ///
    /// The existing reconstruction policies bound jobs and chunk sizes and
    /// select serial arithmetic for small shards. Targets execute in sequence;
    /// the GF8 [`crate::galois_8::ReedSolomon::reconstruct_opt_with_workspace_par`]
    /// entry point also batches independent `Option<Vec<u8>>` outputs. Every
    /// concurrent call needs its own shard storage and may share this immutable
    /// plan. Execution performs no inversion-cache lookup or plan rebuild.
    ///
    /// ```
    /// use rustfs_erasure_codec::{galois_16::ReedSolomon, ShardSlot};
    /// let codec = ReedSolomon::new(4, 2)?;
    /// let mut shards = vec![vec![[3u8, 7]; 512 * 1024]; 6];
    /// codec.encode(&mut shards)?;
    /// let mut slots: Vec<_> = shards.into_iter().map(ShardSlot::new_present).collect();
    /// slots[0].mark_missing();
    /// let workspace = codec.prepare_reconstruct_workspace(&slots)?;
    /// codec.reconstruct_with_workspace_par(&mut slots, &workspace)?;
    /// # Ok::<(), rustfs_erasure_codec::Error>(())
    /// ```
    #[cfg(feature = "std")]
    pub fn reconstruct_with_workspace_par<T: ReconstructShard<F>>(
        &self,
        shards: &mut [T],
        workspace: &ReconstructWorkspace<F>,
    ) -> Result<(), Error>
    where
        F::Elem: Send + Sync,
    {
        self.validate_reconstruct_workspace(shards, workspace)?;
        let (data_policy, parity_policy) = self
            .policy_cache
            .reconstruct_stage_policies(workspace.plan.data_only());
        self.execute_classic_plan_with(
            shards,
            &workspace.plan,
            |data_stage, row, inputs, output| {
                self.code_some_slices_with_policy_raw(
                    &[row],
                    inputs,
                    &mut [output],
                    if data_stage {
                        data_policy
                    } else {
                        parity_policy
                    },
                );
            },
        )
    }

    pub(crate) fn validate_reconstruct_workspace<T: ReconstructShard<F>>(
        &self,
        shards: &[T],
        workspace: &ReconstructWorkspace<F>,
    ) -> Result<(), Error> {
        check_piece_count!(all => self, shards);
        if self.is_leopard_family() {
            return Err(Error::UnsupportedCodecFamily);
        }
        if workspace.format.data_shard_count() < self.data_shard_count() {
            return Err(Error::TooFewDataShards);
        }
        if workspace.format.data_shard_count() > self.data_shard_count() {
            return Err(Error::TooManyDataShards);
        }
        if workspace.format.parity_shard_count() < self.parity_shard_count() {
            return Err(Error::TooFewParityShards);
        }
        if workspace.format.parity_shard_count() > self.parity_shard_count() {
            return Err(Error::TooManyParityShards);
        }
        if self.encoding_format() != &workspace.format {
            return Err(Error::InvalidCustomMatrix);
        }
        self.validate_classic_plan_layout(
            shards.iter().map(ReconstructShard::len),
            &workspace.plan.shape,
        )
    }

    /// Reconstruct all missing shards (data and parity).
    ///
    /// Missing shards should be zero-length; present shards must have valid data.
    pub fn reconstruct<T: ReconstructShard<F>>(&self, slices: &mut [T]) -> Result<(), Error> {
        if self.is_leopard_gf8_family() {
            return self.reconstruct_leopard_gf8(slices, false);
        }
        if self.is_leopard_gf16_family() {
            return self.reconstruct_leopard_gf16(slices, false);
        }
        self.reconstruct_internal(slices, ReconstructionGoal::All)
    }

    /// Reconstruct only missing data shards (parity shards are not recovered).
    pub fn reconstruct_data<T: ReconstructShard<F>>(&self, slices: &mut [T]) -> Result<(), Error> {
        if self.is_leopard_gf8_family() {
            return self.reconstruct_leopard_gf8(slices, true);
        }
        if self.is_leopard_gf16_family() {
            return self.reconstruct_leopard_gf16(slices, true);
        }
        self.reconstruct_internal(slices, ReconstructionGoal::Data)
    }

    /// Reconstruct only shards marked `true` in the `required` mask.
    pub fn reconstruct_some<T: ReconstructShard<F>>(
        &self,
        shards: &mut [T],
        required: &[bool],
    ) -> Result<(), Error> {
        if required.len() != self.data_shard_count() && required.len() != self.total_shard_count() {
            return Err(Error::InvalidShardFlags);
        }

        if self.is_leopard_gf8_family() {
            return self.reconstruct_leopard_impl(
                shards,
                |index| required.get(index).copied().unwrap_or(false),
                |present, outputs, inputs, data, parity| {
                    super::leopard_gf8::reconstruct_with_tables_with_options(
                        present,
                        outputs,
                        inputs,
                        data,
                        parity,
                        self.options.leopard_parallelism,
                    )
                },
            );
        }
        if self.is_leopard_gf16_family() {
            return self.reconstruct_leopard_impl(
                shards,
                |index| required.get(index).copied().unwrap_or(false),
                |present, outputs, inputs, data, parity| {
                    super::leopard::leopard_gf16_reconstruct(
                        present,
                        outputs,
                        inputs,
                        data,
                        parity,
                        self.options.leopard_parallelism,
                    )
                },
            );
        }
        self.reconstruct_internal(shards, ReconstructionGoal::Required(required))
    }

    /// Validate both generic and concrete Option recovery with the same error
    /// ordering before any destination is initialized or modified.
    #[inline]
    fn validate_leopard_reconstruction<T: ReconstructShard<F>>(
        &self,
        slices: &mut [T],
        required: &impl Fn(usize) -> bool,
    ) -> Result<Option<(usize, usize)>, Error> {
        check_piece_count!(all => self, slices);

        let mut shard_len = None;
        let mut number_present = 0;
        let mut requested_outputs = 0;
        for (index, shard) in slices.iter_mut().enumerate() {
            let declared_len = shard.len();
            if let Some(data) = shard.get() {
                let len = data.len();
                if len == 0 {
                    return Err(Error::EmptyShard);
                }
                if declared_len != Some(len)
                    || shard_len.is_some_and(|previous| previous != len)
                    || !len.is_multiple_of(64)
                {
                    return Err(Error::IncorrectShardSize);
                }
                let bytes = F::as_gf8_slice(data).ok_or(Error::UnsupportedCodecFamily)?;
                if bytes.len() != len {
                    return Err(Error::IncorrectShardSize);
                }
                shard_len = Some(len);
                number_present += 1;
            } else {
                if declared_len.is_some() {
                    return Err(Error::IncorrectShardSize);
                }
                requested_outputs += usize::from(required(index));
            }
        }
        if number_present < self.data_shard_count() {
            return Err(Error::TooFewShardsPresent);
        }
        if requested_outputs == 0 {
            return Ok(None);
        }
        Ok(Some((
            shard_len.ok_or(Error::TooFewShardsPresent)?,
            requested_outputs,
        )))
    }

    /// Validate every present shard before initializing recovery destinations.
    /// Missing, unrequested shards remain erasures in the FFT decoder but have
    /// no output buffer, so only requested shards are allocated or published.
    fn reconstruct_leopard_impl<T: ReconstructShard<F>>(
        &self,
        slices: &mut [T],
        required: impl Fn(usize) -> bool,
        reconstruct_fn: impl FnOnce(
            &[bool],
            &mut [DecodeOutput<'_>],
            &[Option<&[u8]>],
            usize,
            usize,
        ) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let Some((shard_len, requested_outputs)) =
            self.validate_leopard_reconstruction(slices, &required)?
        else {
            return Ok(());
        };

        self.reconstruct_leopard_staged(
            slices,
            &required,
            reconstruct_fn,
            shard_len,
            requested_outputs,
        )
    }

    #[cfg_attr(all(feature = "std", target_arch = "x86_64"), inline(never))]
    #[cfg_attr(not(all(feature = "std", target_arch = "x86_64")), inline(always))]
    fn reconstruct_leopard_staged<T: ReconstructShard<F>>(
        &self,
        slices: &mut [T],
        required: &impl Fn(usize) -> bool,
        reconstruct_fn: impl FnOnce(
            &[bool],
            &mut [DecodeOutput<'_>],
            &[Option<&[u8]>],
            usize,
            usize,
        ) -> Result<(), Error>,
        shard_len: usize,
        requested_outputs: usize,
    ) -> Result<(), Error> {
        // Bound inline staging to std x86; other targets retain the
        // existing heap-based staging path.
        #[cfg(all(feature = "std", target_arch = "x86_64"))]
        if slices.len() <= 32
            && let Some(bytes) = slices.len().checked_mul(shard_len)
            && bytes <= LEOPARD_INLINE_RECOVERY_BYTES
        {
            return self.reconstruct_leopard_small(
                slices,
                required,
                reconstruct_fn,
                shard_len,
                bytes,
            );
        }
        // A valid decode has at most one missing shard per parity shard.
        // The packed path handles inconsistent user shards with overflow storage.
        #[cfg(all(feature = "std", target_arch = "x86_64"))]
        if slices.len() <= 32
            && self
                .parity_shard_count()
                .checked_mul(shard_len)
                .is_some_and(|bytes| bytes <= LEOPARD_INLINE_RECOVERY_BYTES)
        {
            return self.reconstruct_leopard_packed(slices, required, reconstruct_fn, shard_len);
        }

        let mut present: SmallVec<bool, 32> = SmallVec::with_capacity(slices.len());
        let mut input_data: SmallVec<Option<&[u8]>, 32> = SmallVec::with_capacity(slices.len());
        // Only requested destinations need staging storage. Preserve their
        // shard indices and ascending publication order for fallible slots.
        let mut recovered_indices: SmallVec<usize, 32> = SmallVec::with_capacity(requested_outputs);
        for (index, shard) in slices.iter_mut().enumerate() {
            let data = shard.get();
            let is_present = data.is_some();
            present.push(is_present);
            if let Some(data) = data {
                let bytes = F::as_gf8_slice(data).ok_or(Error::UnsupportedCodecFamily)?;
                if data.len() != shard_len || bytes.len() != shard_len {
                    return Err(Error::IncorrectShardSize);
                }
                input_data.push(Some(bytes));
            } else {
                input_data.push(None);
                if required(index) {
                    recovered_indices.push(index);
                }
            }
        }
        let recovered_len = recovered_indices
            .len()
            .checked_mul(shard_len)
            .ok_or(Error::TooManyShards)?;
        let mut staging = LeopardStaging::new(recovered_len);
        let recovered = &mut staging.0;
        let mut outputs: SmallVec<DecodeOutput<'_>, 32> = recovered_indices
            .iter()
            .copied()
            .zip(recovered.chunks_exact_mut(shard_len))
            .collect();
        reconstruct_fn(
            &present,
            &mut outputs,
            &input_data,
            self.data_shard_count(),
            self.parity_shard_count(),
        )?;
        drop(outputs);
        drop(input_data);

        // A destination can reject initialization (for example a short fixed
        // buffer). Decode first so that every slot marked present during
        // publication immediately receives valid bytes, even if a later slot
        // rejects its buffer. Unrequested shards are never initialized.
        for (index, bytes) in recovered_indices
            .into_iter()
            .zip(recovered.chunks_exact(shard_len))
        {
            let data = match slices[index].get_or_initialize(shard_len) {
                Ok(data) | Err(Ok(data)) => data,
                Err(Err(error)) => return Err(error),
            };
            if data.len() != shard_len {
                return Err(Error::IncorrectShardSize);
            }
            let destination = F::as_gf8_slice_mut(data).ok_or(Error::UnsupportedCodecFamily)?;
            if destination.len() != shard_len {
                return Err(Error::IncorrectShardSize);
            }
            destination.copy_from_slice(bytes);
        }
        Ok(())
    }

    #[cfg(all(feature = "std", target_arch = "x86_64"))]
    #[inline(never)]
    fn reconstruct_leopard_small<T: ReconstructShard<F>>(
        &self,
        slices: &mut [T],
        required: &impl Fn(usize) -> bool,
        reconstruct_fn: impl FnOnce(
            &[bool],
            &mut [DecodeOutput<'_>],
            &[Option<&[u8]>],
            usize,
            usize,
        ) -> Result<(), Error>,
        shard_len: usize,
        active_bytes: usize,
    ) -> Result<(), Error> {
        // These are private staging bytes, so errors and unwinds cannot modify
        // the caller's missing slots before successful decoding.
        let mut scratch = [0u8; LEOPARD_INLINE_RECOVERY_BYTES];
        let mut present: SmallVec<bool, 32> = SmallVec::new();
        let mut inputs: SmallVec<Option<&[u8]>, 32> = SmallVec::new();
        let mut outputs: SmallVec<DecodeOutput<'_>, 32> = SmallVec::new();
        let mut requested: SmallVec<bool, 32> = SmallVec::new();
        for (index, (shard, output)) in slices
            .iter_mut()
            .zip(scratch[..active_bytes].chunks_exact_mut(shard_len))
            .enumerate()
        {
            let data = shard.get();
            present.push(data.is_some());
            if let Some(data) = data {
                let bytes = F::as_gf8_slice(data).ok_or(Error::UnsupportedCodecFamily)?;
                if data.len() != shard_len || bytes.len() != shard_len {
                    return Err(Error::IncorrectShardSize);
                }
                inputs.push(Some(bytes));
                requested.push(false);
            } else {
                inputs.push(None);
                let is_required = required(index);
                if is_required {
                    outputs.push((index, output));
                }
                requested.push(is_required);
            }
        }
        reconstruct_fn(
            &present,
            &mut outputs,
            &inputs,
            self.data_shard_count(),
            self.parity_shard_count(),
        )?;
        drop(outputs);
        drop(inputs);
        for ((shard, bytes), is_required) in slices
            .iter_mut()
            .zip(scratch[..active_bytes].chunks_exact(shard_len))
            .zip(requested)
        {
            if !is_required {
                continue;
            }
            publish_leopard_staged_shard!(F, shard, bytes, shard_len);
        }
        Ok(())
    }

    fn reconstruct_leopard_gf8<T: ReconstructShard<F>>(
        &self,
        slices: &mut [T],
        data_only: bool,
    ) -> Result<(), Error> {
        self.reconstruct_leopard_impl(
            slices,
            |index| !data_only || index < self.data_shard_count(),
            |present, outputs, inputs, data, parity| {
                super::leopard_gf8::reconstruct_with_tables_with_options(
                    present,
                    outputs,
                    inputs,
                    data,
                    parity,
                    self.options.leopard_parallelism,
                )
            },
        )
    }

    fn reconstruct_leopard_gf16<T: ReconstructShard<F>>(
        &self,
        slices: &mut [T],
        data_only: bool,
    ) -> Result<(), Error> {
        self.reconstruct_leopard_impl(
            slices,
            |index| !data_only || index < self.data_shard_count(),
            |present, outputs, inputs, data, parity| {
                super::leopard::leopard_gf16_reconstruct(
                    present,
                    outputs,
                    inputs,
                    data,
                    parity,
                    self.options.leopard_parallelism,
                )
            },
        )
    }

    /// Substitute surviving systematic data before solving parity equations.
    /// All Classic constructors, including custom matrices, have identity data
    /// rows. Only the missing-data coefficients need pivot elimination. Wide
    /// layouts with at most four missing data rows retain those rows explicitly
    /// and represent surviving systematic rows by their unit coefficients.
    fn build_data_decode_matrix(&self, valid_indices: &[usize]) -> Result<DecodeMatrix<F>, Error> {
        use crate::matrix::Matrix;

        let data_count = self.data_shard_count();
        debug_assert_eq!(valid_indices.len(), data_count);
        debug_assert!(valid_indices.windows(2).all(|pair| pair[0] < pair[1]));
        let matrix = self.encoding_format().matrix();
        let present_count = valid_indices.partition_point(|&index| index < data_count);
        if present_count + 1 == data_count {
            let missing = valid_indices[..present_count]
                .iter()
                .enumerate()
                .find_map(|(index, &valid)| (index != valid).then_some(index))
                .unwrap_or(present_count);
            let parity_row = matrix.get_row(valid_indices[present_count]);
            let pivot = parity_row[missing];
            if pivot == F::zero() {
                return Err(Error::InvalidCustomMatrix);
            }
            let reciprocal = F::div(F::one(), pivot);
            if data_count >= 64 {
                let mut coefficients = Vec::with_capacity(data_count);
                coefficients.extend(
                    valid_indices[..present_count]
                        .iter()
                        .map(|&index| F::mul(reciprocal, parity_row[index])),
                );
                coefficients.push(reciprocal);
                return Ok(DecodeMatrix::compact(data_count, &[missing], coefficients));
            }
            let mut decode = Matrix::new(data_count, data_count);
            for (column, &index) in valid_indices[..present_count].iter().enumerate() {
                decode.set(index, column, F::one());
                // In characteristic two, subtracting the known data terms
                // from the parity equation uses the field's addition.
                decode.set(missing, column, F::mul(reciprocal, parity_row[index]));
            }
            decode.set(missing, present_count, reciprocal);
            return Ok(DecodeMatrix::dense(decode));
        }

        let missing_count = data_count - present_count;
        if present_count != 0 && missing_count > 1 {
            let mut missing: SmallVec<usize, 32> = SmallVec::new();
            let mut known = valid_indices[..present_count].iter().copied().peekable();
            for index in 0..data_count {
                if known.peek() == Some(&index) {
                    known.next();
                } else {
                    missing.push(index);
                }
            }

            // Selected survivor equations are [I 0; B C] after ordering
            // columns as known/unknown data. Eliminate only C in [C | B | I]
            // to obtain [I | C^-1 B | C^-1]. In characteristic two the known
            // terms use addition. The right-hand side keeps original input
            // order: known systematic shards, then selected parity shards.
            let mut equations = Matrix::<F>::new(missing_count, missing_count + data_count);
            for (row, &index) in valid_indices[present_count..].iter().enumerate() {
                let coefficients = matrix.get_row(index);
                for (column, &index) in missing.iter().enumerate() {
                    equations.set(row, column, coefficients[index]);
                }
                for (column, &index) in valid_indices[..present_count].iter().enumerate() {
                    equations.set(row, missing_count + column, coefficients[index]);
                }
                equations.set(row, missing_count + present_count + row, F::one());
            }
            equations
                .gaussian_elim()
                .map_err(|_| Error::InvalidCustomMatrix)?;

            if data_count >= 64 && missing_count <= 4 {
                let mut coefficients = Vec::with_capacity(missing_count * data_count);
                for row in 0..missing_count {
                    coefficients.extend_from_slice(&equations.get_row(row)[missing_count..]);
                }
                return Ok(DecodeMatrix::compact(data_count, &missing, coefficients));
            }

            let mut decode = Matrix::new(data_count, data_count);
            for (column, &index) in valid_indices[..present_count].iter().enumerate() {
                decode.set(index, column, F::one());
            }
            for (row, &index) in missing.iter().enumerate() {
                for (column, &value) in equations.get_row(row)[missing_count..].iter().enumerate() {
                    decode.set(index, column, value);
                }
            }
            return Ok(DecodeMatrix::dense(decode));
        }

        // With no surviving systematic data, every equation is unknown: keep
        // the existing dense inverse and its full SIMD row widths. The single
        // equation above retains its direct reciprocal without a work matrix.
        let mut selected = Matrix::new(data_count, data_count);
        for (row, &index) in valid_indices.iter().enumerate() {
            for column in 0..data_count {
                selected.set(row, column, matrix.get(index, column));
            }
        }
        selected
            .invert()
            .map(DecodeMatrix::dense)
            .map_err(|_| Error::InvalidCustomMatrix)
    }

    pub(crate) fn get_data_decode_matrix(
        &self,
        valid_indices: &[usize],
        invalid_indices: &[usize],
    ) -> Result<DecodeMatrix<F>, Error> {
        if valid_indices.len() != self.data_shard_count() {
            return Err(Error::TooFewShardsPresent);
        }

        // Ordered erasures before the last selected survivor uniquely determine
        // the first k inputs. Later missing parity never participates in this
        // inverse, so keep it out of both the lookup and insertion keys. The
        // common pattern without a trailing erasure keeps its original slice.
        let cache_erasures = match (valid_indices.last(), invalid_indices.last()) {
            (Some(&last_selected), Some(&last_missing))
                if self.options.inversion_cache && last_missing > last_selected =>
            {
                &invalid_indices[..invalid_indices.partition_point(|&index| index < last_selected)]
            }
            _ => invalid_indices,
        };

        let cache_hash = self
            .options
            .inversion_cache
            .then(|| self.data_decode_matrix_cache.hash_key(cache_erasures));
        if let Some(hash) = cache_hash {
            #[cfg(feature = "std")]
            self.reconstruction_cache_metrics
                .requests
                .fetch_add(1, Ordering::Relaxed);

            if let Some(entry) = self
                .data_decode_matrix_cache
                .get_hashed(hash, cache_erasures)
            {
                #[cfg(feature = "std")]
                self.reconstruction_cache_metrics
                    .hits
                    .fetch_add(1, Ordering::Relaxed);
                return Ok(entry);
            }

            #[cfg(feature = "std")]
            self.reconstruction_cache_metrics
                .misses
                .fetch_add(1, Ordering::Relaxed);
        }
        let data_decode_matrix = self.build_data_decode_matrix(valid_indices)?;
        if let Some(hash) = cache_hash {
            let data_decode_matrix = data_decode_matrix.clone();
            let insertion = self.data_decode_matrix_cache.insert_hashed(
                hash,
                Vec::from(cache_erasures),
                data_decode_matrix,
            );
            #[cfg(feature = "std")]
            {
                self.reconstruction_cache_metrics
                    .evictions
                    .fetch_add(insertion.evictions, Ordering::Relaxed);
                if insertion.inserted {
                    self.reconstruction_cache_metrics
                        .inserts
                        .fetch_add(1, Ordering::Relaxed);
                }
            }
            #[cfg(not(feature = "std"))]
            let _ = insertion;
        }
        Ok(data_decode_matrix)
    }

    fn reconstruct_internal<T: ReconstructShard<F>>(
        &self,
        shards: &mut [T],
        goal: ReconstructionGoal<'_>,
    ) -> Result<(), Error> {
        self.with_classic_reconstruction(
            shards,
            goal,
            |missing, _| {
                Some(move |shards: &mut [T], shard_len| {
                    self.execute_classic_single_parity_erasure(shards, goal, missing, shard_len)
                })
            },
            |shards, plan| self.execute_classic_plan_serial(shards, plan),
        )
    }

    #[inline(never)]
    pub(crate) fn execute_classic_single_parity_erasure<T: ReconstructShard<F>>(
        &self,
        shards: &mut [T],
        goal: ReconstructionGoal<'_>,
        missing: usize,
        shard_len: usize,
    ) -> Result<(), Error> {
        let data_shards = self.data_shard_count();
        let data = missing < data_shards;
        let requested = match goal {
            ReconstructionGoal::All => true,
            ReconstructionGoal::Data => data,
            ReconstructionGoal::Required(required) => {
                required.get(missing).copied().unwrap_or(false)
            }
        };
        #[cfg(feature = "std")]
        self.runtime_profile_metrics.record_reconstruct(
            matches!(goal, ReconstructionGoal::Data),
            usize::from(requested && data),
            usize::from(requested && !data),
            false,
        );
        if !requested {
            return Ok(());
        }
        let (before, destination_and_after) = shards.split_at_mut(missing);
        let (destination, after) = destination_and_after.split_first_mut().unwrap();
        let mut inputs: SmallVec<&[F::Elem], 32> = SmallVec::with_capacity(data_shards);
        for shard in before.iter_mut().chain(after) {
            let input = shard.get().ok_or(Error::TooFewShardsPresent)?;
            if input.len() != shard_len {
                return Err(Error::IncorrectShardSize);
            }
            inputs.push(input);
        }
        #[cfg(feature = "std")]
        if data {
            self.runtime_profile_metrics
                .record_reconstruct_data_stage(shard_len, 1);
        } else {
            self.runtime_profile_metrics
                .record_reconstruct_parity_stage(shard_len, 1);
        }
        // In characteristic two the all-ones parity row solves for any
        // single erasure, regardless of the missing shard's position.
        let row = self.encoding_format().matrix().get_row(data_shards);
        Self::reconstruct_classic_output(destination, shard_len, |output| {
            self.code_classic_recovery_serial(&[row], &inputs, &mut [output]);
        })?;
        Ok(())
    }
}

#[cfg(all(feature = "std", target_arch = "x86_64"))]
mod packed;

#[cfg(test)]
mod tests;
