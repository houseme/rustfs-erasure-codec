extern crate alloc;

use alloc::vec;
#[cfg(feature = "std")]
use core::sync::atomic::{AtomicBool, Ordering};

use smallvec::SmallVec;

use crate::Field;
use crate::errors::Error;

use super::{ReedSolomon, VERIFY_INLINE_SCRATCH_ELEMS, VerifyWorkspace};

const LEOPARD_VERIFY_INLINE_SCRATCH_ELEMS: usize = 1024;

#[cfg(feature = "std")]
const GF16_VERIFY_STRIPE_BYTES: usize = 1024 * 1024;
#[cfg(feature = "std")]
const GF16_SINGLE_PARITY_VERIFY_STRIPE_BYTES: usize = 256 * 1024;

impl<F: Field> ReedSolomon<F> {
    fn check_classic_parity<T, U>(
        &self,
        inputs: &[T],
        to_check: &[T],
        buffer: &mut [U],
    ) -> Result<bool, Error>
    where
        T: AsRef<[F::Elem]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    {
        if self.fast_one_parity_enabled() {
            self.encode_fast_one_parity(inputs, buffer);
        } else {
            self.encode_classic_matrix(inputs, buffer)?;
        }
        Ok(buffer
            .iter()
            .zip(to_check)
            .all(|(expected, actual)| expected.as_ref() == actual.as_ref()))
    }

    fn verify_leopard_with_buffer<T, U>(
        &self,
        slices: &[T],
        parity: &mut [U],
    ) -> Result<bool, Error>
    where
        T: AsRef<[F::Elem]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    {
        let data = &slices[0..self.data_shard_count()];
        let to_check = &slices[self.data_shard_count()..];
        if self.is_leopard_gf8_family() {
            self.encode_leopard_gf8_sep(data, parity)?;
        } else {
            self.encode_leopard_gf16_sep(data, parity)?;
        }

        for (expected, actual) in parity.iter().zip(to_check.iter()) {
            if expected.as_ref() != actual.as_ref() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Verify Leopard parity shards by re-encoding and comparing.
    fn verify_leopard<T: AsRef<[F::Elem]>>(&self, slices: &[T]) -> Result<bool, Error> {
        let slice_len = slices[0].as_ref().len();
        let parity_count = self.parity_shard_count();
        if parity_count == 1 {
            if slice_len == super::LEOPARD_SHARD_MULTIPLE {
                return self.verify_leopard_with_buffer(
                    slices,
                    &mut [[F::zero(); super::LEOPARD_SHARD_MULTIPLE]],
                );
            }
            return self.verify_leopard_with_buffer(slices, &mut [vec![F::zero(); slice_len]]);
        }

        let scratch_len = parity_count
            .checked_mul(slice_len)
            .ok_or(Error::TooManyShards)?;
        if scratch_len <= LEOPARD_VERIFY_INLINE_SCRATCH_ELEMS {
            return self.verify_leopard_inline(slices, slice_len, scratch_len);
        }

        let mut scratch = vec![F::zero(); scratch_len];
        self.verify_leopard_contiguous(slices, slice_len, &mut scratch)
    }

    // Keep the stack buffer out of the other verification paths.
    #[inline(never)]
    fn verify_leopard_inline<T: AsRef<[F::Elem]>>(
        &self,
        slices: &[T],
        slice_len: usize,
        scratch_len: usize,
    ) -> Result<bool, Error> {
        let mut scratch = [F::zero(); LEOPARD_VERIFY_INLINE_SCRATCH_ELEMS];
        self.verify_leopard_contiguous(slices, slice_len, &mut scratch[..scratch_len])
    }

    #[inline]
    fn verify_leopard_contiguous<T: AsRef<[F::Elem]>>(
        &self,
        slices: &[T],
        slice_len: usize,
        scratch: &mut [F::Elem],
    ) -> Result<bool, Error> {
        let mut buffer_views: SmallVec<[&mut [F::Elem]; 8]> =
            SmallVec::with_capacity(self.parity_shard_count());
        buffer_views.extend(scratch.chunks_mut(slice_len));
        self.verify_leopard_with_buffer(slices, &mut buffer_views)
    }

    fn verify_classic_copies<T: AsRef<[F::Elem]>>(&self, slices: &[T]) -> Option<bool> {
        if self.is_leopard_family() {
            return None;
        }
        let rows = self.get_parity_rows();
        let one = F::one();
        if (0..self.parity_shard_count()).any(|index| rows.get_row(index)[0] != one) {
            return None;
        }

        // A single data shard with coefficient one is copied to each parity shard.
        let data = slices[0].as_ref();
        Some(slices[1..].iter().all(|parity| parity.as_ref() == data))
    }

    /// Verify that parity shards are consistent with data shards.
    ///
    /// Returns `true` if valid, `false` if corrupted.
    pub fn verify<T: AsRef<[F::Elem]>>(&self, slices: &[T]) -> Result<bool, Error> {
        check_piece_count!(all => self, slices);
        check_slices!(multi => slices);

        if self.data_shard_count() == 1
            && let Some(valid) = self.verify_classic_copies(slices)
        {
            return Ok(valid);
        }

        if self.is_leopard_gf8_family() || self.is_leopard_gf16_family() {
            return self.verify_leopard(slices);
        }

        let slice_len = slices[0].as_ref().len();
        let data = &slices[0..self.data_shard_count()];
        let to_check = &slices[self.data_shard_count()..];

        let scratch_len = self.parity_shard_count() * slice_len;
        let mut scratch: SmallVec<[F::Elem; VERIFY_INLINE_SCRATCH_ELEMS]> =
            SmallVec::with_capacity(scratch_len);
        scratch.resize(scratch_len, F::zero());
        let mut buffer_views: SmallVec<[&mut [F::Elem]; 32]> =
            SmallVec::with_capacity(self.parity_shard_count());
        buffer_views.extend(scratch.chunks_mut(slice_len));

        self.check_classic_parity(data, to_check, &mut buffer_views)
    }

    #[inline]
    fn verify_workspace_shard_len<T: AsRef<[F::Elem]>>(
        &self,
        slices: &[T],
    ) -> Result<usize, Error> {
        check_piece_count!(all => self, slices);
        let shard_len = slices[0].as_ref().len();
        if shard_len == 0 {
            return Err(Error::EmptyShard);
        }
        if slices[1..]
            .iter()
            .any(|shard| shard.as_ref().len() != shard_len)
        {
            return Err(Error::IncorrectShardSize);
        }
        Ok(shard_len)
    }

    /// Verify using a pre-allocated [`VerifyWorkspace`] to avoid repeated allocation.
    pub fn verify_with_workspace<T>(
        &self,
        slices: &[T],
        workspace: &mut VerifyWorkspace<F>,
    ) -> Result<bool, Error>
    where
        T: AsRef<[F::Elem]>,
    {
        let shard_len = self.verify_workspace_shard_len(slices)?;
        workspace.prepare(self, shard_len);
        self.verify_with_validated_buffer(slices, workspace.as_mut_shards())
    }

    /// Verify with the parallel policy and reusable parity scratch.
    ///
    /// Uses the same execution path as [`Self::verify_with_buffer_par`], including
    /// its serial fallback and Leopard-family dispatch. The workspace retains
    /// parity storage between calls and adapts to a different codec or shard
    /// length. Invalid input counts and lengths are rejected before resizing it.
    ///
    /// Keep one workspace per concurrent operation. This avoids recreating the
    /// parity scratch on repeated calls; codec-specific internal workspaces keep
    /// their existing allocation and caching behavior.
    ///
    /// ```
    /// use rustfs_erasure_codec::{galois_16::ReedSolomon, VerifyWorkspace};
    /// let codec = ReedSolomon::new(4, 2)?;
    /// let mut shards = vec![vec![[0u8; 2]; 1024]; 6];
    /// codec.encode(&mut shards)?;
    /// let mut workspace = VerifyWorkspace::new(&codec, 1024);
    /// for _ in 0..3 {
    ///     assert!(codec.verify_with_workspace_par(&shards, &mut workspace)?);
    /// }
    /// # Ok::<(), rustfs_erasure_codec::Error>(())
    /// ```
    #[cfg(feature = "std")]
    pub fn verify_with_workspace_par<T>(
        &self,
        slices: &[T],
        workspace: &mut VerifyWorkspace<F>,
    ) -> Result<bool, Error>
    where
        F::Elem: Send + Sync,
        T: AsRef<[F::Elem]> + Sync,
    {
        let shard_len = self.verify_workspace_shard_len(slices)?;
        workspace.prepare(self, shard_len);
        let buffer = workspace.as_mut_shards();
        if self.is_leopard_family() {
            return self.verify_with_buffer_par(slices, buffer);
        }
        let (data, to_check) = slices.split_at(self.data_shard_count());
        if self.fast_one_parity_enabled() {
            return Ok(self.check_fast_one_parity_par(data, to_check, buffer));
        }
        self.encode_classic_sep_par_validated(data, buffer, shard_len)?;
        Ok(buffer
            .iter()
            .zip(to_check)
            .all(|(expected, actual)| expected.as_slice() == actual.as_ref()))
    }

    #[cfg(feature = "std")]
    fn check_fast_one_parity_par<T, U>(&self, data: &[T], to_check: &[T], buffer: &mut [U]) -> bool
    where
        T: AsRef<[F::Elem]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    {
        self.encode_fast_one_parity_par(data, buffer);
        buffer[0].as_ref() == to_check[0].as_ref()
    }

    /// Verify using a caller-provided scratch buffer.
    pub fn verify_with_buffer<T, U>(&self, slices: &[T], buffer: &mut [U]) -> Result<bool, Error>
    where
        T: AsRef<[F::Elem]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    {
        check_piece_count!(all => self, slices);
        check_piece_count!(parity_buf => self, buffer);
        check_slices!(multi => slices, multi => buffer);
        self.verify_with_validated_buffer(slices, buffer)
    }

    // Callers validate the input shards and validate or prepare the parity buffer.
    fn verify_with_validated_buffer<T, U>(
        &self,
        slices: &[T],
        buffer: &mut [U],
    ) -> Result<bool, Error>
    where
        T: AsRef<[F::Elem]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    {
        if self.is_leopard_gf8_family() || self.is_leopard_gf16_family() {
            return self.verify_leopard_with_buffer(slices, buffer);
        }

        let data = &slices[0..self.data_shard_count()];
        let to_check = &slices[self.data_shard_count()..];

        self.check_classic_parity(data, to_check, buffer)
    }

    /// Parallel version of [`verify_with_buffer`](Self::verify_with_buffer).
    #[cfg(feature = "std")]
    pub fn verify_with_buffer_par<T, U>(
        &self,
        slices: &[T],
        buffer: &mut [U],
    ) -> Result<bool, Error>
    where
        F::Elem: Send + Sync,
        T: AsRef<[F::Elem]> + Sync,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]> + Send,
    {
        check_piece_count!(all => self, slices);
        check_piece_count!(parity_buf => self, buffer);
        check_slices!(multi => slices, multi => buffer);
        if self.is_leopard_gf8_family()
            || (self.is_leopard_gf16_family() && self.parity_shard_count() == 1)
        {
            return self.verify_leopard_with_buffer(slices, buffer);
        }

        let data = &slices[0..self.data_shard_count()];
        let to_check = &slices[self.data_shard_count()..];

        if self.is_leopard_gf16_family() {
            self.encode_leopard_gf16_sep_par(data, buffer)?;
            let jobs = self
                .options
                .leopard_parallelism
                .parity_comparison_jobs(data[0].as_ref().len());
            if jobs > 1 {
                use rayon::prelude::*;

                let per_job = buffer.len().div_ceil(jobs);
                return Ok(buffer
                    .par_chunks_mut(per_job)
                    .zip(to_check.par_chunks(per_job))
                    .all(|(buffer, to_check)| {
                        buffer
                            .iter()
                            .zip(to_check)
                            .all(|(expected, actual)| expected.as_ref() == actual.as_ref())
                    }));
            }
        } else if self.fast_one_parity_enabled() {
            return Ok(self.check_fast_one_parity_par(data, to_check, buffer));
        } else {
            self.encode_sep_par(data, buffer)?;
        }

        Ok(buffer
            .iter()
            .zip(to_check.iter())
            .all(|(expected, actual)| expected.as_ref() == actual.as_ref()))
    }

    #[cfg(feature = "std")]
    fn verify_leopard_gf16_stripes<const STRIPE_BYTES: usize, T>(
        &self,
        slices: &[T],
        shard_len: usize,
    ) -> Result<bool, Error>
    where
        F::Elem: Send + Sync,
        T: AsRef<[F::Elem]>,
    {
        let shards: SmallVec<[&[F::Elem]; 96]> = slices.iter().map(AsRef::as_ref).collect();
        if shards.iter().any(|shard| shard.len() != shard_len) {
            return Err(Error::IncorrectShardSize);
        }

        let mut scratch = vec![F::zero(); self.parity_shard_count() * STRIPE_BYTES];
        let (parity_scratch, _) = scratch.as_chunks_mut::<STRIPE_BYTES>();
        let mut valid = true;
        for start in (0..shard_len).step_by(STRIPE_BYTES) {
            let size = STRIPE_BYTES.min(shard_len - start);
            let end = start + size;
            let stripe: SmallVec<[&[F::Elem]; 96]> =
                shards.iter().map(|shard| &shard[start..end]).collect();
            let mut outputs: SmallVec<[&mut [F::Elem]; 16]> = parity_scratch
                .iter_mut()
                .map(|output| &mut output[..size])
                .collect();
            if valid {
                valid = self.verify_with_buffer_par(&stripe, &mut outputs)?;
            } else {
                // Preserve byte-view validation after a mismatch. The
                // remaining stripes cannot change the verification result.
                self.encode_leopard_sep_inner(
                    &stripe[..self.data_shard_count()],
                    &mut outputs,
                    |_, _, _, _| Ok(()),
                )?;
            }
        }
        Ok(valid)
    }

    #[cfg(feature = "std")]
    #[inline(never)]
    fn try_verify_classic_xor<T: AsRef<[F::Elem]>>(
        &self,
        shards: &[T],
        shard_len: usize,
    ) -> Option<bool> {
        use rayon::prelude::*;

        if !super::leopard::is_byte_field::<F>() {
            return None;
        }
        let group_len = self.parallel_blocked_xor_group_len(shard_len)?;
        let views = shards
            .iter()
            .map(|shard| F::as_gf8_slice(shard.as_ref()).filter(|bytes| bytes.len() == shard_len))
            .collect::<Option<SmallVec<[&[u8]; 17]>>>()?;
        let (parity, data) = views.split_last()?;

        let prefix_len = super::CODE_SLICE_MIN_CHUNK_BYTES;
        let (prefix, remaining) = parity.split_at(prefix_len);
        let mismatch = AtomicBool::new(false);
        if !Self::classic_xor_matches(data, prefix, 0, &mismatch) {
            return Some(false);
        }
        Some(
            remaining
                .par_chunks(group_len)
                .enumerate()
                .all(|(index, group)| {
                    Self::classic_xor_matches(
                        data,
                        group,
                        prefix_len + index * group_len,
                        &mismatch,
                    )
                }),
        )
    }

    #[cfg(feature = "std")]
    #[inline(never)]
    fn classic_xor_matches(
        data: &[&[u8]],
        parity: &[u8],
        start: usize,
        mismatch: &AtomicBool,
    ) -> bool {
        use super::{CODE_SLICE_DEFAULT_CHUNK_BYTES, leopard_gf16::ops::xor_shards};

        let mut scratch = [0; CODE_SLICE_DEFAULT_CHUNK_BYTES];
        parity
            .chunks(CODE_SLICE_DEFAULT_CHUNK_BYTES)
            .enumerate()
            .all(|(index, actual)| {
                if mismatch.load(Ordering::Relaxed) {
                    return false;
                }
                let expected = &mut scratch[..actual.len()];
                xor_shards(
                    data.iter().copied(),
                    expected,
                    start + index * CODE_SLICE_DEFAULT_CHUNK_BYTES,
                );
                if expected != actual {
                    // This flag only reports failure; workers do not share scratch data.
                    mismatch.store(true, Ordering::Relaxed);
                    return false;
                }
                true
            })
    }

    /// Parallel version of [`verify`](Self::verify).
    #[cfg(feature = "std")]
    pub fn verify_par<T>(&self, slices: &[T]) -> Result<bool, Error>
    where
        F::Elem: Send + Sync,
        T: AsRef<[F::Elem]> + Sync,
    {
        check_piece_count!(all => self, slices);
        check_slices!(multi => slices);

        if self.data_shard_count() == 1
            && let Some(valid) = self.verify_classic_copies(slices)
        {
            return Ok(valid);
        }

        if self.is_leopard_gf8_family() {
            return self.verify_leopard(slices);
        }

        let slice_len = slices[0].as_ref().len();
        if self.is_leopard_gf16_family() && self.parity_shard_count() == 1 {
            // Keep the per-stripe encoder's data views in its inline storage.
            if self.data_shard_count() <= 32
                && slice_len >= 4 * GF16_VERIFY_STRIPE_BYTES
                && slice_len.is_multiple_of(super::LEOPARD_SHARD_MULTIPLE)
            {
                return self
                    .verify_leopard_gf16_stripes::<GF16_SINGLE_PARITY_VERIFY_STRIPE_BYTES, _>(
                        slices, slice_len,
                    );
            }
            return self.verify_leopard(slices);
        }

        if self.is_leopard_gf16_family()
            && self.data_shard_count() <= 64
            && (2..=16).contains(&self.parity_shard_count())
            && slice_len >= 2 * GF16_VERIFY_STRIPE_BYTES
            && slice_len.is_multiple_of(super::LEOPARD_SHARD_MULTIPLE)
            && self
                .options
                .leopard_parallelism
                .can_verify_gf16_in_stripes(GF16_VERIFY_STRIPE_BYTES)
        {
            return self
                .verify_leopard_gf16_stripes::<GF16_VERIFY_STRIPE_BYTES, _>(slices, slice_len);
        }
        if cfg!(any(target_arch = "aarch64", target_arch = "x86_64"))
            && slice_len >= 4 * 1024 * 1024
            && self.fast_one_parity_enabled()
            && (4..=16).contains(&self.data_shard_count())
            && let Some(valid) = self.try_verify_classic_xor(slices, slice_len)
        {
            return Ok(valid);
        }
        let scratch_len = self
            .parity_shard_count()
            .checked_mul(slice_len)
            .ok_or(Error::TooManyShards)?;
        let mut scratch: SmallVec<[F::Elem; VERIFY_INLINE_SCRATCH_ELEMS]> =
            SmallVec::with_capacity(scratch_len);
        scratch.resize(scratch_len, F::zero());
        let mut buffer_views: SmallVec<[&mut [F::Elem]; 32]> =
            SmallVec::with_capacity(self.parity_shard_count());
        buffer_views.extend(scratch.chunks_mut(slice_len));

        self.verify_with_buffer_par(slices, &mut buffer_views)
    }
}
