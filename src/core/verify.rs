extern crate alloc;

use alloc::vec;
#[cfg(feature = "std")]
use core::sync::atomic::{AtomicBool, Ordering};

use smallvec::SmallVec;

use crate::Field;
use crate::errors::Error;

use super::{
    CODE_SLICE_LARGE_CHUNK_BYTES, CODE_SLICE_MIN_CHUNK_BYTES, ReedSolomon,
    VERIFY_INLINE_SCRATCH_ELEMS, VerifyWorkspace,
};

const LEOPARD_VERIFY_INLINE_SCRATCH_ELEMS: usize = 1024;

#[cfg(feature = "std")]
const GF16_VERIFY_STRIPE_BYTES: usize = 1024 * 1024;
#[cfg(feature = "std")]
const GF16_SINGLE_PARITY_VERIFY_STRIPE_BYTES: usize = 256 * 1024;

impl<F: Field> ReedSolomon<F> {
    // All callers validate the inputs and validate or prepare the parity buffer.
    fn verify_with_validated_buffer<T, U>(
        &self,
        slices: &[T],
        buffer: &mut [U],
    ) -> Result<bool, Error>
    where
        T: AsRef<[F::Elem]>,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]>,
    {
        let (data, to_check) = slices.split_at(self.data_shard_count());
        self.encode_sep_validated(data, buffer)?;
        Ok(buffer
            .iter()
            .zip(to_check)
            .all(|(expected, actual)| expected.as_ref() == actual.as_ref()))
    }

    /// Verify Leopard parity shards by re-encoding and comparing.
    fn verify_leopard<T: AsRef<[F::Elem]>>(
        &self,
        slices: &[T],
        slice_len: usize,
    ) -> Result<bool, Error> {
        let parity_count = self.parity_shard_count();
        if parity_count == 1 {
            if slice_len == super::LEOPARD_SHARD_MULTIPLE {
                return self.verify_with_validated_buffer(
                    slices,
                    &mut [[F::zero(); super::LEOPARD_SHARD_MULTIPLE]],
                );
            }
            return self.verify_with_validated_buffer(slices, &mut [vec![F::zero(); slice_len]]);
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
        self.verify_with_validated_buffer(slices, &mut buffer_views)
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
    /// Returns `true` if valid, `false` if corrupted. Classic verification
    /// uses at most 262,144 elements of scratch per parity shard.
    pub fn verify<T: AsRef<[F::Elem]>>(&self, slices: &[T]) -> Result<bool, Error> {
        let slice_len = self.validated_shard_len(slices)?;

        if self.data_shard_count() == 1
            && let Some(valid) = self.verify_classic_copies(slices)
        {
            return Ok(valid);
        }

        if self.is_leopard_family() {
            return self.verify_leopard(slices, slice_len);
        }

        let stripe_len = slice_len.min(CODE_SLICE_LARGE_CHUNK_BYTES);
        let scratch_len = self
            .parity_shard_count()
            .checked_mul(stripe_len)
            .ok_or(Error::TooManyShards)?;
        let mut scratch: SmallVec<[F::Elem; VERIFY_INLINE_SCRATCH_ELEMS]> =
            SmallVec::with_capacity(scratch_len);
        scratch.resize(scratch_len, F::zero());
        let mut buffer_views: SmallVec<[&mut [F::Elem]; 32]> =
            SmallVec::with_capacity(self.parity_shard_count());
        buffer_views.extend(scratch.chunks_mut(stripe_len));

        // A multi-chunk encoder must see the same input views for every chunk.
        if slice_len > CODE_SLICE_MIN_CHUNK_BYTES {
            self.verify_stripes(slices, slice_len, &mut buffer_views, |stripe, outputs| {
                self.verify_with_validated_buffer(stripe, outputs)
            })
        } else {
            self.verify_with_validated_buffer(slices, &mut buffer_views)
        }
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
        let shard_len = self.validated_shard_len(slices)?;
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
        let shard_len = self.validated_shard_len(slices)?;
        workspace.prepare(self, shard_len);
        self.verify_with_validated_buffer_par(slices, workspace.as_mut_shards(), shard_len)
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
        self.verify_with_validated_buffer_par(slices, buffer, slices[0].as_ref().len())
    }

    #[cfg(feature = "std")]
    fn verify_with_validated_buffer_par<T, U>(
        &self,
        slices: &[T],
        buffer: &mut [U],
        shard_len: usize,
    ) -> Result<bool, Error>
    where
        F::Elem: Send + Sync,
        T: AsRef<[F::Elem]> + Sync,
        U: AsRef<[F::Elem]> + AsMut<[F::Elem]> + Send,
    {
        if self.is_leopard_gf8_family()
            || (self.is_leopard_gf16_family() && self.parity_shard_count() == 1)
        {
            return self.verify_with_validated_buffer(slices, buffer);
        }

        let (data, to_check) = slices.split_at(self.data_shard_count());
        if !self.is_leopard_family() && !self.fast_one_parity_enabled() {
            self.encode_classic_matrix_with_decision(
                data,
                buffer,
                shard_len,
                self.verify_parallel_policy(shard_len),
                0,
            )?;
        } else {
            self.encode_sep_par_validated(data, buffer, shard_len)?;
        }
        if self.is_leopard_gf16_family() {
            let jobs = self
                .options
                .leopard_parallelism
                .parity_comparison_jobs(shard_len);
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
        }

        Ok(buffer
            .iter()
            .zip(to_check.iter())
            .all(|(expected, actual)| expected.as_ref() == actual.as_ref()))
    }

    // Capture stable views before any partial verification. Reuse both the
    // scratch and the view storage, including for the short final stripe.
    fn verify_stripes<T: AsRef<[F::Elem]>>(
        &self,
        slices: &[T],
        shard_len: usize,
        outputs: &mut [&mut [F::Elem]],
        mut verify: impl FnMut(&[&[F::Elem]], &mut [&mut [F::Elem]]) -> Result<bool, Error>,
    ) -> Result<bool, Error> {
        let shards: SmallVec<[&[F::Elem]; 96]> = slices.iter().map(AsRef::as_ref).collect();
        if shards.iter().any(|shard| shard.len() != shard_len) {
            return Err(Error::IncorrectShardSize);
        }

        let stripe_len = outputs[0].len();
        if stripe_len == shard_len {
            return verify(&shards, outputs);
        }
        let mut stripe: SmallVec<[&[F::Elem]; 96]> = SmallVec::with_capacity(shards.len());
        let mut valid = true;
        for start in (0..shard_len).step_by(stripe_len) {
            let size = stripe_len.min(shard_len - start);
            let end = start + size;
            stripe.clear();
            stripe.extend(shards.iter().map(|shard| &shard[start..end]));
            if size < stripe_len {
                super::leopard::truncate_lane_views(outputs, size);
            }
            if valid {
                valid = verify(&stripe, outputs)?;
                if !valid && !self.is_leopard_family() {
                    return Ok(false);
                }
            } else {
                // Preserve byte-view validation after a mismatch. The
                // remaining stripes cannot change the verification result.
                self.encode_leopard_sep_inner(
                    &stripe[..self.data_shard_count()],
                    outputs,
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
        let slice_len = self.validated_shard_len(slices)?;

        if self.data_shard_count() == 1
            && let Some(valid) = self.verify_classic_copies(slices)
        {
            return Ok(valid);
        }

        if self.is_leopard_gf8_family() {
            return self.verify_leopard(slices, slice_len);
        }

        let mut stripe_len = slice_len;
        let mut matrix_decision = None;
        if self.is_leopard_gf16_family() && self.parity_shard_count() == 1 {
            // Keep the per-stripe encoder's data views in its inline storage.
            if self.data_shard_count() > 32 || slice_len < 4 * GF16_VERIFY_STRIPE_BYTES {
                return self.verify_leopard(slices, slice_len);
            }
            stripe_len = GF16_SINGLE_PARITY_VERIFY_STRIPE_BYTES;
        } else if self.is_leopard_gf16_family()
            && self.data_shard_count() <= 64
            && (2..=16).contains(&self.parity_shard_count())
            && slice_len >= 2 * GF16_VERIFY_STRIPE_BYTES
            && self
                .options
                .leopard_parallelism
                .can_verify_gf16_in_stripes(GF16_VERIFY_STRIPE_BYTES)
        {
            stripe_len = GF16_VERIFY_STRIPE_BYTES;
        } else if cfg!(any(target_arch = "aarch64", target_arch = "x86_64"))
            && slice_len >= 4 * 1024 * 1024
            && self.fast_one_parity_enabled()
            && (4..=16).contains(&self.data_shard_count())
            && let Some(valid) = self.try_verify_classic_xor(slices, slice_len)
        {
            return Ok(valid);
        } else if slice_len > CODE_SLICE_MIN_CHUNK_BYTES
            && !self.is_leopard_family()
            && !self.fast_one_parity_enabled()
        {
            // Decide once for the original shard. A single job can reuse the
            // serial scratch budget. Parallel jobs keep their full input span.
            let decision = self.verify_parallel_policy(slice_len);
            if !decision.use_parallel {
                stripe_len = slice_len.min(CODE_SLICE_LARGE_CHUNK_BYTES);
            }
            matrix_decision = Some(decision);
        }
        let scratch_len = self
            .parity_shard_count()
            .checked_mul(stripe_len)
            .ok_or(Error::TooManyShards)?;
        let mut scratch: SmallVec<[F::Elem; VERIFY_INLINE_SCRATCH_ELEMS]> =
            SmallVec::with_capacity(scratch_len);
        scratch.resize(scratch_len, F::zero());
        let mut buffer_views: SmallVec<[&mut [F::Elem]; 32]> =
            SmallVec::with_capacity(self.parity_shard_count());
        buffer_views.extend(scratch.chunks_mut(stripe_len));

        if let Some(decision) = matrix_decision {
            self.verify_stripes(slices, slice_len, &mut buffer_views, |stripe, outputs| {
                let (data, parity) = stripe.split_at(self.data_shard_count());
                self.encode_classic_matrix_with_decision(
                    data,
                    outputs,
                    data[0].len(),
                    decision,
                    0,
                )?;
                Ok(outputs
                    .iter()
                    .zip(parity)
                    .all(|(expected, actual)| *expected == *actual))
            })
        } else if stripe_len < slice_len {
            self.verify_stripes(slices, slice_len, &mut buffer_views, |stripe, outputs| {
                self.verify_with_validated_buffer_par(stripe, outputs, stripe[0].len())
            })
        } else {
            self.verify_with_validated_buffer_par(slices, &mut buffer_views, slice_len)
        }
    }
}

#[cfg(feature = "std")]
std::thread_local! {
    // Take ownership during verification. Nested Rayon work on the same
    // thread must never borrow or overwrite the outer operation's scratch.
    static GF8_VERIFY: core::cell::Cell<Option<VerifyWorkspace<crate::galois_8::Field>>> =
        const { core::cell::Cell::new(None) };
}

#[cfg(feature = "std")]
impl ReedSolomon<crate::galois_8::Field> {
    /// Verify GF8 shards with the codec's verification policy.
    ///
    /// Classic matrix layouts of up to 32 shards reuse at most 4 MiB of
    /// parity payload per calling thread. Use `verify_with_workspace_par`
    /// for explicit ownership and lifetime, or `verify_par` for transient
    /// scratch. A mismatch may stop work before the remaining bytes are read.
    pub fn verify_opt<T: AsRef<[u8]> + Sync>(&self, slices: &[T]) -> Result<bool, Error> {
        const MAX_SCRATCH: usize = 4 * 1024 * 1024;
        if self.is_leopard_gf8_family() {
            return self.verify(slices);
        }
        if self.is_leopard_family()
            || self.fast_one_parity_enabled()
            || self.data_shard_count() == 1
            || self.total_shard_count() > 32
        {
            return self.verify_par(slices);
        }
        check_piece_count!(all => self, slices);
        // Snapshot the input views once. A custom AsRef may change lengths
        // between calls. Validate even the last parity before any early exit.
        let views: SmallVec<[&[u8]; 32]> = slices.iter().map(AsRef::as_ref).collect();
        let len = self.validated_shard_len(&views)?;
        if len <= CODE_SLICE_MIN_CHUNK_BYTES {
            return self.verify_par(&views);
        }
        let decision = self.verify_parallel_policy(len);
        let parity = self.parity_shard_count();
        // Avoid scheduling the full body when the first verification chunk
        // already disagrees. Smaller inputs keep a single matrix execution.
        let prefix = if decision.use_parallel && len >= 2 * CODE_SLICE_LARGE_CHUNK_BYTES {
            CODE_SLICE_MIN_CHUNK_BYTES
        } else {
            0
        };
        let mut width = (len - prefix).min(MAX_SCRATCH / parity);
        if !decision.use_parallel {
            width = width.min(CODE_SLICE_LARGE_CHUNK_BYTES);
        }
        let mut workspace = GF8_VERIFY
            .try_with(core::cell::Cell::take)
            .ok()
            .flatten()
            .filter(|w| w.parity_shards() == parity && w.shard_len().is_some_and(|n| n >= width))
            .unwrap_or_else(|| VerifyWorkspace::new(self, width));
        let mut start = 0;
        let mut valid = true;
        while start < len {
            let leading = start == 0 && prefix != 0;
            let size = (len - start).min(if leading { prefix } else { width });
            let end = start + size;
            let stripe: SmallVec<[&[u8]; 32]> = views.iter().map(|s| &s[start..end]).collect();
            let mut outputs: SmallVec<[&mut [u8]; 32]> = workspace
                .as_mut_shards()
                .iter_mut()
                .map(|s| &mut s[..size])
                .collect();
            if leading || size <= CODE_SLICE_MIN_CHUNK_BYTES {
                valid = self.verify_with_validated_buffer(&stripe, &mut outputs)?;
            } else {
                let (data, actual) = stripe.split_at(self.data_shard_count());
                // A short final tile of a larger operation must qualify on
                // its own. Only the first body directly follows the prefix.
                let verified_prefix = if start == prefix { prefix } else { 0 };
                self.encode_classic_matrix_with_decision(
                    data,
                    &mut outputs,
                    size,
                    decision,
                    verified_prefix,
                )?;
                valid = outputs
                    .iter()
                    .zip(actual)
                    .all(|(out, input)| *out == *input);
            }
            if !valid {
                break;
            }
            start = end;
        }
        let _ = GF8_VERIFY.try_with(|cache| cache.set(Some(workspace)));
        Ok(valid)
    }
}
