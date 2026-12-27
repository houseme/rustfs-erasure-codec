extern crate alloc;

use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use crate::Field;
use crate::errors::Error;
use crate::matrix::{Matrix, MatrixRowRange};

use super::{
    CodecFamily, CodecOptions, DATA_DECODE_MATRIX_CACHE_MAX_CAPACITY,
    DATA_DECODE_MATRIX_CACHE_MIN_CAPACITY, EncodingFormat, InversionCache, MatrixMode,
    ReconstructionCacheMemory, ReedSolomon,
};
#[cfg(feature = "std")]
use super::{
    ReconstructionCacheMetrics, ReconstructionCacheStats, RuntimeProfileMetrics,
    RuntimeProfileStats,
};

impl<F: Field> ReedSolomon<F> {
    fn normalize_inversion_cache_max_bytes(requested_bytes: usize) -> usize {
        if requested_bytes == 0 {
            super::inversion_cache::DEFAULT_INVERSION_CACHE_MAX_BYTES
        } else {
            requested_bytes
        }
    }

    pub(crate) fn normalize_inversion_cache_capacity(
        data_shards: usize,
        parity_shards: usize,
        requested_capacity: usize,
    ) -> usize {
        if requested_capacity > 0 {
            return requested_capacity;
        }

        Self::recommended_inversion_cache_capacity(data_shards, parity_shards)
    }

    pub(crate) fn derive_inversion_cache_capacity(
        data_shards: usize,
        parity_shards: usize,
    ) -> usize {
        let total_shards = data_shards.saturating_add(parity_shards);
        let heuristic = total_shards
            .saturating_mul(parity_shards.max(1))
            .saturating_mul(2);
        let rounded = heuristic
            .checked_next_power_of_two()
            .unwrap_or(DATA_DECODE_MATRIX_CACHE_MAX_CAPACITY);

        rounded.clamp(
            DATA_DECODE_MATRIX_CACHE_MIN_CAPACITY,
            DATA_DECODE_MATRIX_CACHE_MAX_CAPACITY,
        )
    }

    pub(crate) fn get_parity_rows(&self) -> MatrixRowRange<'_, F> {
        self.encoding_format()
            .matrix()
            .row_range(self.data_shard_count(), self.total_shard_count())
    }

    pub(crate) fn build_matrix(
        data_shards: usize,
        total_shards: usize,
    ) -> Result<Matrix<F>, Error> {
        let mut vandermonde = Matrix::vandermonde(total_shards, data_shards);

        #[cfg(feature = "experimental-matrix-builder")]
        if core::mem::size_of::<F::Elem>() != 0
            && F::supports_matrix_workspace_reuse()
            && data_shards.saturating_mul(data_shards) > 512
        {
            vandermonde
                .make_systematic_with_workspace()
                .map_err(|_| Error::InvalidCustomMatrix)?;
            return Ok(vandermonde);
        }

        let top = vandermonde.sub_matrix(0, 0, data_shards, data_shards);
        let top_inverted = top.invert().map_err(|_| Error::InvalidCustomMatrix)?;

        vandermonde.make_systematic(&top_inverted);
        Ok(vandermonde)
    }

    pub(crate) fn build_cauchy_matrix(
        data_shards: usize,
        total_shards: usize,
    ) -> Result<Matrix<F>, Error> {
        let mut result = Matrix::new(total_shards, data_shards);

        for r in 0..total_shards {
            if r < data_shards {
                result.set(r, r, F::one());
            } else {
                for c in 0..data_shards {
                    let denominator = F::add(F::nth(r), F::nth(c));
                    if denominator == F::zero() {
                        return Err(Error::InvalidCustomMatrix);
                    }
                    result.set(r, c, F::div(F::one(), denominator));
                }
            }
        }

        Ok(result)
    }

    pub(crate) fn build_jerasure_like_matrix(
        data_shards: usize,
        total_shards: usize,
    ) -> Result<Matrix<F>, Error> {
        let mut vm = Matrix::vandermonde(total_shards, data_shards);

        vm.set(0, 0, F::one());
        for i in 1..data_shards {
            vm.set(0, i, F::zero());
        }

        for i in 0..data_shards.saturating_sub(1) {
            vm.set(total_shards - 1, i, F::zero());
        }
        vm.set(total_shards - 1, data_shards - 1, F::one());

        for i in 0..data_shards {
            let mut r = i;
            while r < total_shards && vm.get(r, i) == F::zero() {
                r += 1;
            }
            if r != i {
                vm.swap_rows(r, i);
            } else if vm.get(i, i) == F::zero() {
                return Err(Error::InvalidCustomMatrix);
            }

            let scale = match vm.get(i, i) {
                diagonal if diagonal == F::zero() => {
                    return Err(Error::InvalidCustomMatrix);
                }
                diagonal if diagonal != F::one() => F::div(F::one(), diagonal),
                _ => F::one(),
            };
            if scale != F::one() {
                for row in 0..total_shards {
                    vm.set(row, i, F::mul(vm.get(row, i), scale));
                }
            }

            for j in 0..data_shards {
                let value = vm.get(i, j);
                if j != i && value != F::zero() {
                    for row in 0..total_shards {
                        vm.set(
                            row,
                            j,
                            F::add(vm.get(row, j), F::mul(value, vm.get(row, i))),
                        );
                    }
                }
            }
        }

        for j in 0..data_shards {
            let value = vm.get(data_shards, j);
            if value == F::zero() {
                return Err(Error::InvalidCustomMatrix);
            }

            if value != F::one() {
                let scale = F::div(F::one(), value);
                for row in data_shards..total_shards {
                    vm.set(row, j, F::mul(vm.get(row, j), scale));
                }
            }
        }

        for row in (data_shards + 1)..total_shards {
            let value = vm.get(row, 0);
            if value == F::zero() {
                return Err(Error::InvalidCustomMatrix);
            }

            if value != F::one() {
                let scale = F::div(F::one(), value);
                for col in 0..data_shards {
                    vm.set(row, col, F::mul(vm.get(row, col), scale));
                }
            }
        }

        Ok(vm)
    }

    /// Build a PARv1-compatible encoding matrix matching `klauspost/reedsolomon`'s
    /// `WithPAR1Matrix()`.
    ///
    /// The top `data_shards` rows form the identity matrix and the bottom parity
    /// rows form a transposed Vandermonde matrix starting at base `1` instead of `0`:
    /// `matrix[r][c] = (c + 1)^(r - data_shards)`.
    fn build_par1_matrix(data_shards: usize, total_shards: usize) -> Result<Matrix<F>, Error> {
        let mut result = Matrix::new(total_shards, data_shards);

        for r in 0..total_shards {
            if r < data_shards {
                result.set(r, r, F::one());
            } else {
                let power = r - data_shards;
                for c in 0..data_shards {
                    let base = F::nth_checked(c + 1).ok_or(Error::TooManyShards)?;
                    result.set(r, c, F::exp(base, power));
                }
            }
        }

        Ok(result)
    }

    pub(crate) fn build_custom_matrix(
        data_shards: usize,
        total_shards: usize,
        custom_matrix: &[Vec<F::Elem>],
    ) -> Result<Matrix<F>, Error> {
        let parity_shards = total_shards.saturating_sub(data_shards);
        if custom_matrix.len() < parity_shards {
            return Err(Error::InvalidCustomMatrix);
        }
        if custom_matrix
            .iter()
            .take(parity_shards)
            .any(|row| row.len() < data_shards)
        {
            return Err(Error::InvalidCustomMatrix);
        }

        let mut result = Matrix::new(total_shards, data_shards);
        for row in 0..data_shards {
            result.set(row, row, F::one());
        }
        for (offset, row) in custom_matrix.iter().take(parity_shards).enumerate() {
            for (col, value) in row.iter().take(data_shards).enumerate() {
                result.set(data_shards + offset, col, *value);
            }
        }

        Ok(result)
    }

    pub(crate) fn build_matrix_with_options(
        data_shards: usize,
        total_shards: usize,
        options: CodecOptions,
    ) -> Result<Matrix<F>, Error> {
        if options.codec_family != CodecFamily::Classic {
            return Err(Error::UnsupportedCodecFamily);
        }

        // Single-parity fast mode is a coding format: every operation must use
        // the same all-ones row, including reconstruction and incremental updates.
        if options.fast_one_parity
            && total_shards == data_shards + 1
            && options.matrix_mode != MatrixMode::Custom
        {
            let mut matrix = Matrix::new(total_shards, data_shards);
            for col in 0..data_shards {
                matrix.set(col, col, F::one());
                matrix.set(data_shards, col, F::one());
            }
            return Ok(matrix);
        }

        match options.matrix_mode {
            MatrixMode::Vandermonde => Self::build_matrix(data_shards, total_shards),
            MatrixMode::Cauchy => Self::build_cauchy_matrix(data_shards, total_shards),
            MatrixMode::JerasureLike => Self::build_jerasure_like_matrix(data_shards, total_shards),
            MatrixMode::Custom => Err(Error::InvalidCustomMatrix),
        }
    }

    /// Create a new codec with default options.
    ///
    /// Returns [`Error::TooFewDataShards`] or [`Error::TooFewParityShards`] if
    /// either count is zero, or [`Error::TooManyShards`] if the total exceeds the field order.
    pub fn new(data_shards: usize, parity_shards: usize) -> Result<ReedSolomon<F>, Error> {
        Self::with_options(data_shards, parity_shards, CodecOptions::default())
    }

    /// Create a new codec with explicit [`CodecOptions`].
    pub fn with_options(
        data_shards: usize,
        parity_shards: usize,
        mut options: CodecOptions,
    ) -> Result<ReedSolomon<F>, Error> {
        if data_shards == 0 {
            return Err(Error::TooFewDataShards);
        }
        if parity_shards == 0 {
            return Err(Error::TooFewParityShards);
        }
        let total_shards = data_shards
            .checked_add(parity_shards)
            .ok_or(Error::TooManyShards)?;

        // Resolve optional Leopard auto-selection before any family-dependent
        // check. With `LeopardMode::Disabled` (the default) or an explicit
        // non-Classic family this is a no-op, so prior behaviour is preserved
        // byte-for-byte.
        options.codec_family = super::leopard::resolve_codec_family(
            options.codec_family,
            options.leopard_mode,
            super::leopard::is_byte_field::<F>(),
            total_shards,
            parity_shards,
        );

        // Family-aware shard cap: Classic is bounded by the field order, while
        // LeopardGF16 supports up to 65536 shards even though it runs on the
        // GF(2^8) field. A plain `total > F::ORDER` here would make an (explicit
        // or auto-selected) GF16 codec with more than 256 shards unconstructible.
        if total_shards > super::leopard::max_total_shards_for_family::<F>(options.codec_family) {
            return Err(Error::TooManyShards);
        }

        super::leopard::validate_leopard_family::<F>(
            options.codec_family,
            data_shards,
            parity_shards,
        )?;

        options.inversion_cache_capacity = Self::normalize_inversion_cache_capacity(
            data_shards,
            parity_shards,
            options.inversion_cache_capacity,
        );
        options.inversion_cache_max_bytes =
            Self::normalize_inversion_cache_max_bytes(options.inversion_cache_max_bytes);

        let matrix = match options.codec_family {
            CodecFamily::Classic => {
                Self::build_matrix_with_options(data_shards, total_shards, options)?
            }
            // Both Leopard families encode and reconstruct entirely through FFT
            // tables. A Classic matrix here would be unused cubic setup work;
            // GF16 also permits more shards than this field can represent.
            CodecFamily::LeopardGF8 | CodecFamily::LeopardGF16 => Matrix::new(0, 0),
        };
        #[cfg(feature = "std")]
        let policy_cache = Self::resolve_policy_cache_with_options(options);

        Ok(ReedSolomon {
            format: EncodingFormat::new(
                data_shards,
                parity_shards,
                options.codec_family,
                Arc::new(matrix),
            ),
            options: options.into(),
            #[cfg(feature = "std")]
            policy_cache,
            data_decode_matrix_cache: InversionCache::new(
                options.inversion_cache_capacity,
                options.inversion_cache_max_bytes,
            ),
            #[cfg(feature = "std")]
            reconstruction_cache_metrics: ReconstructionCacheMetrics::default(),
            #[cfg(feature = "std")]
            runtime_profile_metrics: RuntimeProfileMetrics::default(),
        })
    }

    /// Returns the number of data shards.
    #[inline]
    pub fn data_shard_count(&self) -> usize {
        self.format.data_shard_count()
    }

    /// Returns the number of parity shards.
    #[inline]
    pub fn parity_shard_count(&self) -> usize {
        self.format.parity_shard_count()
    }

    /// Returns the total number of shards (data + parity).
    #[inline]
    pub fn total_shard_count(&self) -> usize {
        self.format.total_shard_count()
    }

    /// Returns the codec family (Classic, LeopardGF8, or LeopardGF16).
    #[inline]
    pub fn codec_family(&self) -> CodecFamily {
        self.format.codec_family()
    }

    /// Returns the required shard length multiple for this codec.
    ///
    /// Classic codecs accept any shard length (`1`). Leopard codecs (`LeopardGF8`
    /// and `LeopardGF16`) require non-zero multiples of [`LEOPARD_SHARD_MULTIPLE`](crate::LEOPARD_SHARD_MULTIPLE) (`64`).
    /// Mirrors `klauspost/reedsolomon`'s `Extensions.ShardSizeMultiple()`.
    #[inline]
    pub fn shard_size_multiple(&self) -> usize {
        if self.is_leopard_family() {
            super::LEOPARD_SHARD_MULTIPLE
        } else {
            1
        }
    }

    /// Returns the logical Leopard GF8 setup shape `(total_shards, data_shards)`,
    /// or `None` for other codec families.
    ///
    /// This compatibility metadata is derived from the shard counts; FFT codecs
    /// do not construct a Classic encoding matrix.
    pub fn leopard_setup_matrix_shape(&self) -> Option<(usize, usize)> {
        self.is_leopard_gf8_family()
            .then_some((self.total_shard_count(), self.data_shard_count()))
    }

    /// Returns the inversion cache capacity.
    pub fn inversion_cache_capacity(&self) -> usize {
        self.options.inversion_cache_capacity
    }

    /// Returns the effective retained inverse-matrix and key byte budget.
    /// A zero option is resolved to the default 8 MiB at construction time.
    pub fn inversion_cache_max_bytes(&self) -> usize {
        self.options.inversion_cache_max_bytes
    }

    /// Snapshot of retained Classic cache storage, independent of profiling flags.
    ///
    /// The cache mutex makes the entry count and byte charge one consistent
    /// snapshot. Reconstruction workspaces may retain evicted matrices beyond
    /// this cache's ownership. See [`ReconstructionCacheMemory`] for accounting.
    pub fn reconstruction_cache_memory(&self) -> ReconstructionCacheMemory {
        self.data_decode_matrix_cache.memory()
    }

    /// Returns the recommended inversion cache capacity for the given shard counts.
    pub fn recommended_inversion_cache_capacity(data_shards: usize, parity_shards: usize) -> usize {
        Self::derive_inversion_cache_capacity(data_shards, parity_shards)
    }

    /// Returns a snapshot of reconstruction cache hit/miss statistics.
    #[cfg(feature = "std")]
    pub fn reconstruction_cache_stats(&self) -> ReconstructionCacheStats {
        self.reconstruction_cache_metrics.snapshot()
    }

    /// Returns a snapshot of runtime profiling metrics.
    #[cfg(feature = "std")]
    pub fn runtime_profile_stats(&self) -> RuntimeProfileStats {
        self.runtime_profile_metrics.snapshot()
    }

    /// Resets all runtime profiling counters to zero.
    #[cfg(feature = "std")]
    pub fn reset_runtime_profile_stats(&self) {
        self.runtime_profile_metrics.reset();
    }

    #[cfg(feature = "std")]
    pub(crate) fn record_reconstruct_entry_path(&self, parallel: bool) {
        self.runtime_profile_metrics
            .record_reconstruct_entry(parallel);
    }

    #[cfg(feature = "std")]
    pub(crate) fn record_reconstruct_opt_fallback_serial_path(&self) {
        self.runtime_profile_metrics
            .record_reconstruct_opt_fallback_serial();
    }

    #[cfg(feature = "std")]
    pub(crate) fn record_reconstruct_runtime(
        &self,
        data_only: bool,
        missing_data_count: usize,
        missing_parity_count: usize,
        all_present: bool,
    ) {
        self.runtime_profile_metrics.record_reconstruct(
            data_only,
            missing_data_count,
            missing_parity_count,
            all_present,
        );
    }

    #[cfg(feature = "std")]
    pub(crate) fn record_reconstruct_data_stage_runtime(
        &self,
        shard_len: usize,
        output_count: usize,
    ) {
        self.runtime_profile_metrics
            .record_reconstruct_data_stage(shard_len, output_count);
    }

    #[cfg(feature = "std")]
    pub(crate) fn record_reconstruct_parity_stage_runtime(
        &self,
        shard_len: usize,
        output_count: usize,
    ) {
        self.runtime_profile_metrics
            .record_reconstruct_parity_stage(shard_len, output_count);
    }

    /// Split a contiguous data buffer into `data_shard_count` equal-length shards.
    ///
    /// Shards are zero-padded when the data does not fill the complete layout.
    /// Classic keeps its minimal element count per shard, including zero for an
    /// empty payload. Leopard uses nonzero, 64-byte-multiple shard lengths so
    /// the result can be passed to the same codec's encoding methods, including
    /// when automatic family selection chose Leopard.
    ///
    /// Save the original element count separately and pass it to [`Self::join`]
    /// after recovery to remove padding. No length metadata is stored in shards.
    pub fn split(&self, data: &[F::Elem]) -> Result<Vec<Vec<F::Elem>>, Error> {
        let data_shards = self.data_shard_count();
        let shard_len = if self.is_leopard_family() {
            super::leopard_aligned_shard_len(data.len(), data_shards)
        } else {
            data.len().div_ceil(data_shards)
        };

        let mut shards = Vec::with_capacity(data_shards);
        for i in 0..data_shards {
            let start = i * shard_len;
            let end = core::cmp::min(start + shard_len, data.len());
            let mut shard = vec![F::zero(); shard_len];
            if start < data.len() {
                shard[..end - start].copy_from_slice(&data[start..end]);
            }
            shards.push(shard);
        }

        Ok(shards)
    }

    /// Join data shards back into a single contiguous buffer.
    ///
    /// Truncates to `out_len` field elements. Requires exactly `data_shard_count` shards.
    pub fn join<T: AsRef<[F::Elem]>>(
        &self,
        shards: &[T],
        out_len: usize,
    ) -> Result<Vec<F::Elem>, Error> {
        check_piece_count!(data => self, shards);
        check_slices!(multi => shards);

        // Validation guarantees equal lengths. A small prefix can still be
        // joined when repeated borrowed shards have a total beyond usize::MAX.
        let available = shards[0].as_ref().len().saturating_mul(shards.len());
        let target_len = core::cmp::min(out_len, available);
        let mut result = Vec::with_capacity(target_len);

        for shard in shards {
            let remaining = target_len.saturating_sub(result.len());
            if remaining == 0 {
                break;
            }

            let data = shard.as_ref();
            let to_take = core::cmp::min(remaining, data.len());
            result.extend_from_slice(&data[..to_take]);
        }

        result.truncate(target_len);
        Ok(result)
    }

    /// Create a Classic codec for legacy PARv1 parity.
    ///
    /// Some PARv1 erasure patterns have singular decode matrices even when
    /// enough shards survive. Use this format for PARv1 interoperability.
    /// The supplied matrix mode and automatic Leopard selection are ignored.
    /// An explicit Leopard family returns [`Error::UnsupportedCodecFamily`].
    pub fn with_par1_matrix(
        data_shards: usize,
        parity_shards: usize,
        options: CodecOptions,
    ) -> Result<Self, Error> {
        Self::with_classic_matrix(data_shards, parity_shards, options, Self::build_par1_matrix)
    }

    /// Create a codec with a user-provided encoding matrix.
    ///
    /// With `fast_one_parity` enabled and a single parity shard, the supplied
    /// parity row must contain only ones; otherwise returns
    /// [`Error::InvalidCustomMatrix`]. Custom matrices always use Classic,
    /// regardless of the automatic Leopard selection mode.
    pub fn with_custom_matrix(
        data_shards: usize,
        parity_shards: usize,
        custom_matrix: &[Vec<F::Elem>],
        options: CodecOptions,
    ) -> Result<ReedSolomon<F>, Error> {
        Self::with_classic_matrix(data_shards, parity_shards, options, |data, total| {
            Self::build_custom_matrix(data, total, custom_matrix)
        })
    }

    fn with_classic_matrix(
        data_shards: usize,
        parity_shards: usize,
        mut options: CodecOptions,
        build_matrix: impl FnOnce(usize, usize) -> Result<Matrix<F>, Error>,
    ) -> Result<Self, Error> {
        if data_shards == 0 {
            return Err(Error::TooFewDataShards);
        }
        if parity_shards == 0 {
            return Err(Error::TooFewParityShards);
        }
        let total_shards = data_shards
            .checked_add(parity_shards)
            .ok_or(Error::TooManyShards)?;
        if total_shards > F::ORDER {
            return Err(Error::TooManyShards);
        }

        // A custom matrix is only meaningful for the Classic family — the Leopard
        // families encode with FFT, not a user matrix. Reject any non-Classic
        // family up front; this subsumes the Leopard-family precondition check,
        // since no Leopard codec can be built through this entry point.
        if options.codec_family != CodecFamily::Classic {
            return Err(Error::UnsupportedCodecFamily);
        }

        options.matrix_mode = MatrixMode::Custom;
        options.inversion_cache_capacity = Self::normalize_inversion_cache_capacity(
            data_shards,
            parity_shards,
            options.inversion_cache_capacity,
        );
        options.inversion_cache_max_bytes =
            Self::normalize_inversion_cache_max_bytes(options.inversion_cache_max_bytes);

        let matrix = build_matrix(data_shards, total_shards)?;
        if options.fast_one_parity
            && parity_shards == 1
            && matrix
                .get_row(data_shards)
                .iter()
                .any(|value| *value != F::one())
        {
            return Err(Error::InvalidCustomMatrix);
        }
        #[cfg(feature = "std")]
        let policy_cache = Self::resolve_policy_cache_with_options(options);

        Ok(ReedSolomon {
            format: EncodingFormat::new(
                data_shards,
                parity_shards,
                options.codec_family,
                Arc::new(matrix),
            ),
            options: options.into(),
            #[cfg(feature = "std")]
            policy_cache,
            data_decode_matrix_cache: InversionCache::new(
                options.inversion_cache_capacity,
                options.inversion_cache_max_bytes,
            ),
            #[cfg(feature = "std")]
            reconstruction_cache_metrics: ReconstructionCacheMetrics::default(),
            #[cfg(feature = "std")]
            runtime_profile_metrics: RuntimeProfileMetrics::default(),
        })
    }
}

#[cfg(feature = "std")]
impl ReedSolomon<crate::galois_8::Field> {
    /// Join byte data shards directly into a writer without allocating an intermediate buffer.
    ///
    /// Writes up to `out_len` bytes (clamped to the total available shard bytes)
    /// and returns the number of bytes written. Requires exactly
    /// `data_shard_count()` equal-length shards. Mirrors `klauspost/reedsolomon`'s
    /// `Encoder.Join(dst io.Writer, shards [][]byte, outSize int)`.
    ///
    /// # Errors
    ///
    /// Returns [`super::stream::StreamError`] wrapping a codec error when shard
    /// counts or lengths are invalid (before any bytes are written), or a write
    /// error carrying the shard index being written on I/O failure.
    pub fn join_to_writer<T: AsRef<[u8]>, W: std::io::Write>(
        &self,
        dst: &mut W,
        shards: &[T],
        out_len: usize,
    ) -> Result<usize, super::stream::StreamError> {
        (|| -> Result<(), Error> {
            check_piece_count!(data => self, shards);
            check_slices!(multi => shards);
            Ok(())
        })()
        .map_err(|error| super::stream::StreamError::codec(0, error))?;

        let available = shards[0].as_ref().len().saturating_mul(shards.len());
        let target_len = core::cmp::min(out_len, available);
        let mut written = 0usize;

        for (index, shard) in shards.iter().enumerate() {
            let remaining = target_len.saturating_sub(written);
            if remaining == 0 {
                break;
            }
            let data = shard.as_ref();
            let to_write = core::cmp::min(remaining, data.len());
            dst.write_all(&data[..to_write])
                .map_err(|error| super::stream::StreamError::write(index, error))?;
            written += to_write;
        }

        Ok(written)
    }
}
