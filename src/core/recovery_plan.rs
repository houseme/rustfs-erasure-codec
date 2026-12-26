extern crate alloc;

use smallvec::SmallVec;

use crate::matrix::Matrix;
use crate::{Error, Field, ReconstructShard};

use super::ReedSolomon;
use super::decode_matrix::DecodeMatrix;

#[derive(Clone, Copy)]
pub(crate) enum ReconstructionGoal<'a> {
    All,
    Data,
    Required(&'a [bool]),
}

/// The same validation state is carried across the present prefix and the
/// recovery suffix, and is also used when checking a reused workspace layout.
#[derive(Default)]
struct ClassicShardLengths {
    shard_len: usize,
    number_present: usize,
}

impl ClassicShardLengths {
    #[inline]
    fn observe(&mut self, length: Option<usize>) -> Result<bool, Error> {
        let Some(length) = length else {
            return Ok(false);
        };
        if length == 0 {
            return Err(Error::EmptyShard);
        }
        if self.shard_len != 0 && length != self.shard_len {
            return Err(Error::IncorrectShardSize);
        }
        self.shard_len = length;
        self.number_present += 1;
        Ok(true)
    }

    /// Stop at the first erasure without reading any suffix length twice.
    #[inline]
    fn scan_present_prefix(
        &mut self,
        lengths: &mut impl Iterator<Item = (usize, Option<usize>)>,
    ) -> Result<Option<usize>, Error> {
        let Some((index, length)) = lengths.next() else {
            return Ok(None);
        };
        if !self.observe(length)? {
            return Ok(Some(index));
        }

        // The first present shard establishes a nonzero length. The common
        // case for the rest of the prefix only needs to match that length.
        let shard_len = self.shard_len;
        for (index, length) in lengths {
            match length {
                Some(length) if length == shard_len => self.number_present += 1,
                None => return Ok(Some(index)),
                Some(0) => return Err(Error::EmptyShard),
                Some(_) => return Err(Error::IncorrectShardSize),
            }
        }
        Ok(None)
    }
}

/// Validated, immutable erasure layout shared by all Classic entry points.
#[derive(Clone, Default)]
pub(crate) struct ClassicReconstructShape {
    pub(crate) shard_len: usize,
    pub(crate) number_present: usize,
    pub(crate) valid_indices: SmallVec<usize, 32>,
    pub(crate) invalid_indices: SmallVec<usize, 32>,
}

impl ClassicReconstructShape {
    pub(crate) fn missing_data_count(&self, data_shards: usize) -> usize {
        self.invalid_indices
            .partition_point(|&index| index < data_shards)
    }
}

/// Matrix planning is completed before any missing destination is initialized.
/// Plans retain inverses independently of the cache, or borrow encoding
/// coefficients when an inverse is unnecessary.
pub(crate) struct ClassicReconstructPlan<F: Field> {
    pub(crate) shape: ClassicReconstructShape,
    // Complete requests borrow the ordered missing indices from shape.
    // A proper subset owns one filtered list; its combined inline capacity
    // preserves the two previous 32-index target buffers without a new spill.
    selected_targets: SmallVec<usize, 64>,
    data_target_count: usize,
    target_mode: ClassicTargetMode,
    pub(crate) direct_parity: bool,
    coefficients: ClassicRecoveryCoefficients<F>,
    parity_decode_rows: SmallVec<SmallVec<F::Elem, 32>, 4>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClassicTargetMode {
    AllMissing,
    DataOnly,
    Selected,
}

enum ClassicRecoveryCoefficients<F: Field> {
    None,
    SingleParity,
    Inverse(DecodeMatrix<F>),
}

/// A bounded range of the plan's data rows followed by its parity rows.
/// Execution borrows the rows from the plan or the encoding matrix without
/// building another table of slice references.
#[cfg(feature = "std")]
pub(crate) struct ClassicReconstructRows<'a, F: Field> {
    plan: &'a ClassicReconstructPlan<F>,
    encoding_matrix: &'a Matrix<F>,
    start: usize,
    len: usize,
}

#[cfg(feature = "std")]
impl<F: Field> ClassicReconstructRows<'_, F> {
    pub(crate) fn split_at(&self, index: usize) -> (Self, Self) {
        assert!(index <= self.len);
        (
            Self {
                len: index,
                ..*self
            },
            Self {
                start: self.start + index,
                len: self.len - index,
                ..*self
            },
        )
    }
}

#[cfg(feature = "std")]
impl<F: Field> crate::matrix::MatrixRows<F::Elem> for ClassicReconstructRows<'_, F> {
    fn len(&self) -> usize {
        self.len
    }

    fn row(&self, index: usize) -> &[F::Elem] {
        assert!(index < self.len);
        let index = self.start + index;
        let data_targets = self.plan.data_targets();
        if index < data_targets.len() {
            return self
                .plan
                .data_row(self.encoding_matrix, data_targets[index]);
        }
        let index = index - data_targets.len();
        if self.plan.direct_parity {
            self.plan.parity_decode_rows[index].as_slice()
        } else {
            self.encoding_matrix
                .get_row(self.plan.parity_targets()[index])
        }
    }
}

impl<F: Field> ClassicReconstructPlan<F> {
    fn new(shape: ClassicReconstructShape, goal: ReconstructionGoal<'_>) -> Self {
        Self {
            shape,
            selected_targets: SmallVec::new(),
            data_target_count: 0,
            target_mode: if matches!(goal, ReconstructionGoal::Data) {
                ClassicTargetMode::DataOnly
            } else {
                ClassicTargetMode::AllMissing
            },
            direct_parity: false,
            coefficients: ClassicRecoveryCoefficients::None,
            parity_decode_rows: SmallVec::new(),
        }
    }

    fn target_indices(&self) -> &[usize] {
        match self.target_mode {
            ClassicTargetMode::Selected => &self.selected_targets,
            ClassicTargetMode::AllMissing | ClassicTargetMode::DataOnly => {
                &self.shape.invalid_indices
            }
        }
    }

    pub(crate) fn data_only(&self) -> bool {
        self.target_mode == ClassicTargetMode::DataOnly
    }

    pub(crate) fn data_targets(&self) -> &[usize] {
        &self.target_indices()[..self.data_target_count]
    }

    pub(crate) fn parity_targets(&self) -> &[usize] {
        if self.data_only() {
            &[]
        } else {
            &self.target_indices()[self.data_target_count..]
        }
    }

    pub(crate) fn has_outputs(&self) -> bool {
        !self.data_targets().is_empty() || !self.parity_targets().is_empty()
    }

    #[cfg(feature = "std")]
    pub(crate) fn row_views<'a>(
        &'a self,
        codec: &'a ReedSolomon<F>,
    ) -> ClassicReconstructRows<'a, F> {
        assert!(
            self.data_targets().is_empty()
                || !matches!(self.coefficients, ClassicRecoveryCoefficients::None)
        );
        ClassicReconstructRows {
            plan: self,
            encoding_matrix: codec.encoding_format().matrix(),
            start: 0,
            len: self.data_targets().len() + self.parity_targets().len(),
        }
    }

    fn data_row<'a>(&'a self, encoding_matrix: &'a Matrix<F>, index: usize) -> &'a [F::Elem] {
        match &self.coefficients {
            ClassicRecoveryCoefficients::None => {
                unreachable!("requested missing data requires recovery coefficients")
            }
            ClassicRecoveryCoefficients::SingleParity => {
                encoding_matrix.get_row(encoding_matrix.row_count() - 1)
            }
            ClassicRecoveryCoefficients::Inverse(inverse) => inverse.missing_row(index),
        }
    }

    pub(crate) fn data_rows<'a>(
        &'a self,
        codec: &'a ReedSolomon<F>,
    ) -> impl ExactSizeIterator<Item = &'a [F::Elem]> {
        let matrix = codec.encoding_format().matrix();
        self.data_targets()
            .iter()
            .map(move |&index| self.data_row(matrix, index))
    }

    pub(crate) fn parity_rows<'a>(
        &'a self,
        codec: &'a ReedSolomon<F>,
    ) -> impl Iterator<Item = &'a [F::Elem]> {
        // Exactly one slice is active. Chaining their exact size hints also
        // keeps bulk callers' existing SmallVec reservation behavior.
        let direct = if self.direct_parity {
            self.parity_decode_rows.as_slice()
        } else {
            &[]
        };
        let encoding = if self.direct_parity {
            &[]
        } else {
            self.parity_targets()
        };
        direct.iter().map(|row| row.as_slice()).chain(
            encoding
                .iter()
                .map(move |&index| codec.encoding_format().matrix().get_row(index)),
        )
    }
}

impl<F: Field> ReedSolomon<F> {
    #[inline]
    fn validate_classic_shard_count(&self, count: usize) -> Result<(), Error> {
        if count < self.total_shard_count() {
            return Err(Error::TooFewShards);
        }
        if count > self.total_shard_count() {
            return Err(Error::TooManyShards);
        }
        Ok(())
    }

    #[cfg(feature = "std")]
    #[inline]
    pub(crate) fn with_classic_reconstruct_plan<T: ReconstructShard<F>>(
        &self,
        shards: &mut [T],
        goal: ReconstructionGoal<'_>,
        execute: impl FnOnce(&mut [T], &ClassicReconstructPlan<F>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.with_classic_reconstruction(
            shards,
            goal,
            |_, _| None::<fn(&mut [T], usize) -> Result<(), Error>>,
            execute,
        )
    }

    /// Keep the validated all-present path free of shape and matrix planning.
    #[inline]
    pub(crate) fn with_classic_reconstruction<T: ReconstructShard<F>, Direct>(
        &self,
        shards: &mut [T],
        goal: ReconstructionGoal<'_>,
        select_single_parity: impl FnOnce(usize, usize) -> Option<Direct>,
        execute: impl FnOnce(&mut [T], &ClassicReconstructPlan<F>) -> Result<(), Error>,
    ) -> Result<(), Error>
    where
        Direct: FnOnce(&mut [T], usize) -> Result<(), Error>,
    {
        if let ReconstructionGoal::Required(required) = goal
            && required.len() != self.data_shard_count()
            && required.len() != self.total_shard_count()
        {
            return Err(Error::InvalidShardFlags);
        }
        self.validate_classic_shard_count(shards.len())?;
        let mut lengths = shards.iter().map(ReconstructShard::len).enumerate();
        let mut state = ClassicShardLengths::default();
        let Some(first_missing) = state.scan_present_prefix(&mut lengths)? else {
            #[cfg(feature = "std")]
            self.runtime_profile_metrics.record_reconstruct(
                matches!(goal, ReconstructionGoal::Data),
                0,
                0,
                true,
            );
            return Ok(());
        };
        if self.fast_one_parity_enabled()
            && F::ORDER.is_power_of_two()
            && let Some(direct) = select_single_parity(first_missing, state.shard_len)
        {
            for (_, length) in lengths {
                state.observe(length)?;
            }
            if state.number_present < self.data_shard_count() {
                return Err(Error::TooFewShardsPresent);
            }
            return direct(shards, state.shard_len);
        }
        // Build the scoped plan in its final storage. Returning large owned
        // shapes/plans through Result needlessly moves their inline metadata.
        let mut plan = ClassicReconstructPlan::new(ClassicReconstructShape::default(), goal);
        self.fill_classic_reconstruct_shape_from_suffix(
            &mut plan.shape,
            lengths,
            state,
            first_missing,
        )?;
        self.fill_classic_reconstruct_plan(&mut plan, goal)?;
        execute(shards, &plan)
    }

    pub(crate) fn classic_reconstruct_shape(
        &self,
        lengths: impl ExactSizeIterator<Item = Option<usize>>,
    ) -> Result<ClassicReconstructShape, Error> {
        self.validate_classic_shard_count(lengths.len())?;
        let mut lengths = lengths.enumerate();
        let mut state = ClassicShardLengths::default();
        if let Some(first_missing) = state.scan_present_prefix(&mut lengths)? {
            let mut shape = ClassicReconstructShape::default();
            self.fill_classic_reconstruct_shape_from_suffix(
                &mut shape,
                lengths,
                state,
                first_missing,
            )?;
            Ok(shape)
        } else {
            // Explicit workspace preparation still needs a shape for later
            // layout validation, but an all-present shape needs no index storage.
            Ok(ClassicReconstructShape {
                shard_len: state.shard_len,
                number_present: state.number_present,
                valid_indices: SmallVec::new(),
                invalid_indices: SmallVec::new(),
            })
        }
    }

    /// Fill a fresh shape without returning its inline index buffers by value.
    fn fill_classic_reconstruct_shape_from_suffix(
        &self,
        shape: &mut ClassicReconstructShape,
        lengths: impl Iterator<Item = (usize, Option<usize>)>,
        mut state: ClassicShardLengths,
        first_missing: usize,
    ) -> Result<(), Error> {
        let data_shards = self.data_shard_count();
        let inline_inputs = data_shards.min(SmallVec::<usize, 32>::inline_size());
        shape
            .valid_indices
            .extend(0..first_missing.min(inline_inputs));
        shape.invalid_indices.push(first_missing);
        // Keep selected inputs inline until every length and the quorum have
        // passed. Failed recovery never needs their spilled index table.
        for (index, length) in lengths {
            if state.observe(length)? {
                if shape.valid_indices.len() < inline_inputs {
                    shape.valid_indices.push(index);
                }
            } else {
                shape.invalid_indices.push(index);
            }
        }
        if state.number_present < data_shards {
            return Err(Error::TooFewShardsPresent);
        }
        shape.shard_len = state.shard_len;
        shape.number_present = state.number_present;
        let remaining = data_shards - shape.valid_indices.len();
        if remaining != 0 {
            // The erasure list completely describes the remaining survivors.
            // Fill their final storage without rereading shard lengths or
            // introducing an auxiliary presence bitmap/index list.
            shape.valid_indices.reserve_exact(remaining);
            let start = shape.valid_indices.last().map_or(0, |index| index + 1);
            let first_erasure = shape
                .invalid_indices
                .partition_point(|&index| index < start);
            let mut missing = shape.invalid_indices[first_erasure..]
                .iter()
                .copied()
                .peekable();
            shape.valid_indices.extend(
                (start..self.total_shard_count())
                    .filter(|index| {
                        if missing.peek() == Some(index) {
                            missing.next();
                            false
                        } else {
                            true
                        }
                    })
                    .take(remaining),
            );
        }
        debug_assert_eq!(shape.valid_indices.len(), data_shards);
        Ok(())
    }

    /// Reusing a plan validates the layout without allocating new index lists.
    #[inline(never)]
    pub(crate) fn validate_classic_plan_layout(
        &self,
        lengths: impl ExactSizeIterator<Item = Option<usize>>,
        expected: &ClassicReconstructShape,
    ) -> Result<(), Error> {
        self.validate_classic_shard_count(lengths.len())?;
        let mut missing = expected.invalid_indices.as_slice();
        let mut next_missing = missing.first().copied().unwrap_or(usize::MAX);
        let mut lengths = lengths.enumerate();
        while let Some((index, length)) = lengths.next() {
            let was_missing = index == next_missing;
            if length != (!was_missing).then_some(expected.shard_len) {
                // Only the already matched live shards establish the observed
                // length. An initial run of missing shards has no length yet.
                let matched_erasures = expected.invalid_indices.len() - missing.len();
                let matched_length = if index > matched_erasures {
                    expected.shard_len
                } else {
                    0
                };
                return Self::validate_changed_classic_plan_layout(
                    core::iter::once((index, length)).chain(lengths),
                    missing,
                    matched_length,
                    expected.shard_len,
                );
            }
            if was_missing {
                missing = &missing[1..];
                next_missing = missing.first().copied().unwrap_or(usize::MAX);
            }
        }
        Ok(())
    }

    /// Check malformed survivor lengths before reporting a pattern mismatch.
    /// The matching prefix has already been validated.
    #[cold]
    #[inline(never)]
    fn validate_changed_classic_plan_layout(
        lengths: impl Iterator<Item = (usize, Option<usize>)>,
        mut missing: &[usize],
        matched_length: usize,
        shard_len: usize,
    ) -> Result<(), Error> {
        let mut state = ClassicShardLengths {
            shard_len: matched_length,
            number_present: 0,
        };
        let mut same_pattern = true;
        for (index, length) in lengths {
            let present = state.observe(length)?;
            let was_missing = missing.first() == Some(&index);
            if was_missing {
                missing = &missing[1..];
            }
            same_pattern &= present != was_missing;
        }
        if !same_pattern {
            return Err(Error::InvalidShardFlags);
        }
        if state.shard_len != shard_len {
            return Err(Error::IncorrectShardSize);
        }
        Ok(())
    }

    pub(crate) fn prepare_classic_reconstruct_plan(
        &self,
        shape: ClassicReconstructShape,
        goal: ReconstructionGoal<'_>,
    ) -> Result<ClassicReconstructPlan<F>, Error> {
        let mut plan = ClassicReconstructPlan::new(shape, goal);
        self.fill_classic_reconstruct_plan(&mut plan, goal)?;
        Ok(plan)
    }

    /// Complete a fresh plan before any caller can initialize destinations.
    /// Workspaces own the result; scoped calls keep it in its execution frame.
    fn fill_classic_reconstruct_plan(
        &self,
        plan: &mut ClassicReconstructPlan<F>,
        goal: ReconstructionGoal<'_>,
    ) -> Result<(), Error> {
        let shape = &plan.shape;
        if shape.number_present < self.data_shard_count() {
            return Err(Error::TooFewShardsPresent);
        }
        if let ReconstructionGoal::Required(required) = goal
            && required.len() != self.data_shard_count()
            && required.len() != self.total_shard_count()
        {
            return Err(Error::InvalidShardFlags);
        }
        let missing_data_count = shape.missing_data_count(self.data_shard_count());
        let missing_data = &shape.invalid_indices[..missing_data_count];
        match goal {
            ReconstructionGoal::All | ReconstructionGoal::Data => {
                plan.data_target_count = missing_data_count;
            }
            ReconstructionGoal::Required(required) => {
                // Share the plan-owned erasure list when nothing is excluded.
                // Only a proper subset needs another index buffer. Scan each
                // request flag once, copying the accepted prefix after the
                // first exclusion rather than filtering it a second time.
                if let Some(first_excluded) = shape
                    .invalid_indices
                    .iter()
                    .position(|&index| !required.get(index).copied().unwrap_or(false))
                {
                    plan.target_mode = ClassicTargetMode::Selected;
                    let targets = &mut plan.selected_targets;
                    targets.extend(&shape.invalid_indices[..first_excluded]);
                    targets.extend(
                        shape.invalid_indices[first_excluded + 1..]
                            .iter()
                            .copied()
                            .filter(|&index| required.get(index).copied().unwrap_or(false)),
                    );
                    plan.data_target_count =
                        targets.partition_point(|&index| index < self.data_shard_count());
                } else {
                    plan.data_target_count = missing_data_count;
                }
            }
        }
        // Selecting requested missing outputs first makes an empty request a
        // validated no-op even when the unused survivor matrix is singular.
        let needs_coefficients = !missing_data.is_empty()
            && (!plan.data_targets().is_empty() || !plan.parity_targets().is_empty());
        if needs_coefficients {
            plan.coefficients = if self.fast_one_parity_enabled() && F::ORDER.is_power_of_two() {
                // Quorum leaves exactly one erasure. In characteristic two,
                // the all-ones parity equation solves for it in survivor order.
                ClassicRecoveryCoefficients::SingleParity
            } else {
                ClassicRecoveryCoefficients::Inverse(
                    self.get_data_decode_matrix(&shape.valid_indices, &shape.invalid_indices)?,
                )
            };
        }
        plan.direct_parity = matches!(goal, ReconstructionGoal::Required(_))
            && !missing_data.is_empty()
            && !plan.parity_targets().is_empty();
        if plan.direct_parity {
            let ClassicRecoveryCoefficients::Inverse(inverse) = &plan.coefficients else {
                unreachable!("composed parity requires an inverse");
            };
            // Borrow these fields separately while filling the independent rows.
            let targets = if plan.target_mode == ClassicTargetMode::Selected {
                plan.selected_targets.as_slice()
            } else {
                shape.invalid_indices.as_slice()
            };
            for &index in &targets[plan.data_target_count..] {
                let parity = self.encoding_format().matrix().get_row(index);
                let row = (0..self.data_shard_count())
                    .map(|column| {
                        // Every surviving systematic data row of the inverse
                        // is a unit row at its selected-input column. Substitute
                        // that known term directly, then compose only missing
                        // data rows. Unrequested missing data still contributes
                        // algebraically without initializing its destination.
                        let survivor = shape.valid_indices[column];
                        let known = if survivor < self.data_shard_count() {
                            parity[survivor]
                        } else {
                            F::zero()
                        };
                        missing_data.iter().fold(known, |sum, &data| {
                            F::add(sum, F::mul(parity[data], inverse.get(data, column)))
                        })
                    })
                    .collect();
                plan.parity_decode_rows.push(row);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
