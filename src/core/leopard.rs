use crate::Field;
use crate::errors::Error;

use super::{CodecFamily, LeopardMode};

/// Maximum total shards (`data + parity`) addressable by each Leopard family.
///
/// GF(2^8) Leopard is bounded by the byte field order; GF(2^16) Leopard uses
/// 16-bit arithmetic and reaches 65536. This is the single source of truth for
/// the family-aware cap enforced in the constructors via
/// [`max_total_shards_for_family`] (returning [`Error::TooManyShards`]); the
/// per-family validators check only field/endian preconditions, not the cap.
pub(crate) const LEOPARD_GF8_MAX_SHARDS: usize = 256;
pub(crate) const LEOPARD_GF16_MAX_SHARDS: usize = 65536;

/// Per-thread heap budget for one Leopard encoder's work buffer and scratch.
/// Immutable FFT plan caches are accounted for separately.
#[cfg(feature = "std")]
pub(crate) const LEOPARD_MAX_CACHED_WORK_BYTES: usize = 4 * 1024 * 1024;

#[cfg(feature = "std")]
pub(crate) fn leopard_work_cache_fits(work_bytes: usize, scratch_bytes: usize) -> bool {
    work_bytes.saturating_add(scratch_bytes) <= LEOPARD_MAX_CACHED_WORK_BYTES
}

/// Shorten the final chunk's lane views without another reference table.
/// This changes only the borrowed lengths; allocation strides stay unchanged.
pub(crate) fn truncate_lane_views<T>(views: &mut [&mut [T]], len: usize) {
    for view in views {
        *view = &mut core::mem::take(view)[..len];
    }
}

/// Parity ceiling at or below which [`LeopardMode::PreferLeopard`] resolves to
/// GF(2^8) Leopard. Above it a GF(2^8) Leopard codec can be constructed but not
/// encoded, so resolution falls back to GF(2^16).
const LEOPARD_GF8_MAX_PARITY: usize = 128;

/// Whether the field explicitly supports the built-in GF(2^8) byte kernels.
///
/// Execution paths still validate every returned view: a safe external Field
/// implementation may return inconsistent views, so this check must never
/// justify an unchecked pointer conversion.
pub(crate) fn is_byte_field<F: Field>() -> bool {
    F::ORDER == 256
        && F::as_gf8_slice(&[]).is_some_and(|slice| slice.is_empty())
        && F::as_gf8_slice_mut(&mut []).is_some_and(|slice| slice.is_empty())
}

pub(crate) fn validate_leopard_shard_len(shard_len: usize) -> Result<(), Error> {
    if shard_len == 0 || !shard_len.is_multiple_of(LEOPARD_SHARD_MULTIPLE) {
        return Err(Error::IncorrectShardSize);
    }

    Ok(())
}

/// Required byte multiple (and cache-line alignment) of every Leopard shard.
///
/// Leopard shards must be a non-zero multiple of this value. Equal to
/// [`SHARD_ALIGNMENT`](crate::galois_8::SHARD_ALIGNMENT).
pub const LEOPARD_SHARD_MULTIPLE: usize = 64;

/// Computes a per-shard length, in bytes, that Leopard will accept for a payload
/// of `data_len` bytes spread across `data_shards` data shards.
///
/// The result is **always a non-zero multiple of [`LEOPARD_SHARD_MULTIPLE`]**,
/// matching Leopard's shard-size validation rule for every input:
///
/// * `data_len == 0` (or any payload smaller than one block) clamps up to
///   [`LEOPARD_SHARD_MULTIPLE`].
/// * `data_shards == 0` is treated as a single shard (no divide-by-zero).
/// * Payloads near [`usize::MAX`] saturate to the largest multiple of
///   [`LEOPARD_SHARD_MULTIPLE`] that fits in a `usize`, rather than overflowing.
pub fn leopard_aligned_shard_len(data_len: usize, data_shards: usize) -> usize {
    // A zero shard count is nonsensical; treat the whole payload as one shard
    // instead of dividing by zero.
    let shards = if data_shards == 0 { 1 } else { data_shards };

    // Bytes per shard, rounding the payload up so every byte has a home.
    // `div_ceil` cannot overflow and `shards >= 1`, so this is total.
    let per_shard = data_len.div_ceil(shards);

    // Round up to the next multiple of LEOPARD_SHARD_MULTIPLE. `per_shard +
    // (MULTIPLE - remainder)` can overflow near usize::MAX, so saturate.
    let remainder = per_shard % LEOPARD_SHARD_MULTIPLE;
    let rounded = if remainder == 0 {
        per_shard
    } else {
        per_shard.saturating_add(LEOPARD_SHARD_MULTIPLE - remainder)
    };

    // Guarantee a non-zero result (covers data_len == 0), then floor back onto a
    // 64-boundary in case the saturation above landed on usize::MAX (which is
    // not itself a multiple of 64). For all normal inputs this is a no-op.
    let clamped = rounded.max(LEOPARD_SHARD_MULTIPLE);
    clamped - (clamped % LEOPARD_SHARD_MULTIPLE)
}

// Colocated with `leopard_aligned_shard_len`; the dispatch helpers below are
// unrelated, so allow the "items after test module" style lint here.
#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod leopard_shard_len_tests {
    use super::{LEOPARD_SHARD_MULTIPLE, leopard_aligned_shard_len, validate_leopard_shard_len};

    #[test]
    fn zero_data_len_clamps_to_multiple() {
        let len = leopard_aligned_shard_len(0, 4);
        assert_eq!(len, LEOPARD_SHARD_MULTIPLE);
        assert!(validate_leopard_shard_len(len).is_ok());
    }

    #[test]
    fn non_multiple_payload_rounds_up() {
        // ceil(100 / 4) = 25 bytes/shard -> rounds up to 64.
        let len = leopard_aligned_shard_len(100, 4);
        assert_eq!(len, 64);
        // 65 bytes/shard -> rounds up to 128.
        let len2 = leopard_aligned_shard_len(65 * 4, 4);
        assert_eq!(len2, 128);
        assert!(len.is_multiple_of(LEOPARD_SHARD_MULTIPLE));
        assert!(validate_leopard_shard_len(len).is_ok());
        assert!(validate_leopard_shard_len(len2).is_ok());
    }

    #[test]
    fn zero_shards_treated_as_one() {
        // ceil(200 / 1) = 200 -> rounds up to 256.
        let len = leopard_aligned_shard_len(200, 0);
        assert_eq!(len, 256);
        assert!(validate_leopard_shard_len(len).is_ok());
    }

    #[test]
    fn near_usize_max_saturates_to_valid_multiple() {
        let len = leopard_aligned_shard_len(usize::MAX, 1);
        assert_ne!(len, 0);
        assert!(len.is_multiple_of(LEOPARD_SHARD_MULTIPLE));
        assert!(validate_leopard_shard_len(len).is_ok());
        // Largest 64-multiple representable in a usize.
        assert_eq!(len, usize::MAX - (usize::MAX % LEOPARD_SHARD_MULTIPLE));
    }
}

pub(crate) fn validate_leopard_family<F: Field>(
    codec_family: CodecFamily,
    data_shards: usize,
    parity_shards: usize,
) -> Result<(), Error> {
    match codec_family {
        CodecFamily::Classic => Ok(()),
        CodecFamily::LeopardGF8 => validate_leopard_gf8::<F>(data_shards, parity_shards),
        CodecFamily::LeopardGF16 => validate_leopard_gf16::<F>(data_shards, parity_shards),
    }
}

/// Maximum representable `data + parity` shard count for a given codec family.
///
/// The generic `total > F::ORDER` guard in `with_options` is only correct for
/// [`CodecFamily::Classic`]: the Leopard codecs run on the GF(2^8) field
/// (`F::ORDER == 256`) but [`CodecFamily::LeopardGF16`] internally uses GF(2^16)
/// arithmetic and supports up to 65536 shards. Using this family-aware cap is
/// what makes an explicit (or auto-selected) `LeopardGF16` codec with more than
/// 256 total shards constructible at all.
pub(crate) fn max_total_shards_for_family<F: Field>(codec_family: CodecFamily) -> usize {
    match codec_family {
        CodecFamily::Classic => F::ORDER,
        CodecFamily::LeopardGF8 => LEOPARD_GF8_MAX_SHARDS,
        CodecFamily::LeopardGF16 => LEOPARD_GF16_MAX_SHARDS,
    }
}

/// Resolve the effective [`CodecFamily`] for an optional [`LeopardMode`].
///
/// Returns the family the codec should actually build. Auto-selection is only
/// eligible when the caller left `codec_family` at [`CodecFamily::Classic`] on a
/// field that explicitly supports the built-in GF(2^8) byte kernels;
/// otherwise the requested family is returned unchanged. Once
/// eligible, `mode` alone decides — [`LeopardMode::Disabled`] maps back to
/// `Classic`, so the default is preserved byte-for-byte.
///
/// The mapping over `total = data + parity` mirrors klauspost/reedsolomon:
///
/// - [`Disabled`](LeopardMode::Disabled): always Classic.
/// - [`AsNeeded`](LeopardMode::AsNeeded): Classic while it fits the byte field,
///   else GF16.
/// - [`PreferGF16`](LeopardMode::PreferGF16): always GF16.
/// - [`PreferLeopard`](LeopardMode::PreferLeopard): GF8 when it fits the byte
///   field and `parity ≤ LEOPARD_GF8_MAX_PARITY`, else GF16.
pub(crate) fn resolve_codec_family(
    requested: CodecFamily,
    mode: LeopardMode,
    is_byte_field: bool,
    total_shards: usize,
    parity_shards: usize,
) -> CodecFamily {
    // Only an untouched Classic request on a byte-oriented field is eligible for
    // auto-selection; everything else passes through unchanged. `mode` is then
    // the single source of truth for the resolved family.
    if requested != CodecFamily::Classic || !is_byte_field {
        return requested;
    }

    match mode {
        LeopardMode::Disabled => CodecFamily::Classic,
        LeopardMode::AsNeeded => {
            if total_shards <= LEOPARD_GF8_MAX_SHARDS {
                CodecFamily::Classic
            } else {
                CodecFamily::LeopardGF16
            }
        }
        LeopardMode::PreferGF16 => CodecFamily::LeopardGF16,
        LeopardMode::PreferLeopard => {
            if total_shards <= LEOPARD_GF8_MAX_SHARDS && parity_shards <= LEOPARD_GF8_MAX_PARITY {
                CodecFamily::LeopardGF8
            } else {
                CodecFamily::LeopardGF16
            }
        }
    }
}

fn leopard_shard_combo_fits(data_shards: usize, parity_shards: usize, order: usize) -> bool {
    let Some(m) = parity_shards.checked_next_power_of_two() else {
        return false;
    };
    if data_shards == 0 || parity_shards == 0 || m == 0 || m > order {
        return false;
    }

    let Some(rounded_data) = data_shards.div_ceil(m).checked_mul(m) else {
        return false;
    };
    rounded_data <= order.saturating_sub(m)
}

fn validate_leopard_gf8<F: Field>(data_shards: usize, parity_shards: usize) -> Result<(), Error> {
    // Only fields explicitly providing compatible, safe byte views support Leopard.
    if !is_byte_field::<F>() {
        return Err(Error::UnsupportedCodecFamily);
    }
    if !leopard_shard_combo_fits(data_shards, parity_shards, LEOPARD_GF8_MAX_SHARDS) {
        return Err(Error::TooManyShards);
    }
    Ok(())
}

fn validate_leopard_gf16<F: Field>(data_shards: usize, parity_shards: usize) -> Result<(), Error> {
    // Only fields explicitly providing compatible, safe byte views support Leopard.
    if !is_byte_field::<F>() {
        return Err(Error::UnsupportedCodecFamily);
    }

    // The GF16 Leopard codec handles bytes as little-endian `u16` split-layout
    // pairs. Big-endian correctness is not yet verified end to end, so reject at
    // construction rather than risk silently producing wrong results
    // (rustfs/backlog#1238). Little-endian builds are unaffected; GF8 Leopard is
    // byte-oriented and endian-agnostic, so it is not gated here.
    if cfg!(target_endian = "big") {
        return Err(Error::UnsupportedCodecFamily);
    }

    if !leopard_shard_combo_fits(data_shards, parity_shards, LEOPARD_GF16_MAX_SHARDS) {
        return Err(Error::TooManyShards);
    }

    Ok(())
}

/// Dispatch encode to the Leopard GF8 FFT engine.
///
/// Accepts `u8` slices directly. The caller (`encode_leopard_gf8_sep`) is responsible
/// for converting from `F::Elem` to `u8` (safe because Leopard GF8 is only
/// instantiated for `galois_8::Field` where `Elem = u8`).
pub(crate) fn leopard_gf8_encode(
    data_shards: usize,
    parity_shards: usize,
    data: &[&[u8]],
    parity: &mut [&mut [u8]],
) -> Result<(), Error> {
    super::leopard_gf8::encode_with_tables(data_shards, parity_shards, data, parity)?;
    Ok(())
}

/// Encode Leopard GF16 parity from byte shard views.
pub(crate) fn leopard_gf16_encode(
    data_shards: usize,
    parity_shards: usize,
    data: &[&[u8]],
    parity: &mut [&mut [u8]],
) -> Result<(), Error> {
    if parity_shards == 1
        && let [output] = parity
    {
        return super::leopard_gf16::encode::encode_single_parity(data_shards, data, output);
    }
    super::leopard_gf16::encode::encode_with_tables16(data_shards, parity_shards, data, parity)?;
    Ok(())
}

#[cfg(feature = "std")]
pub(super) fn leopard_gf16_encode_par(
    data: &[&[u8]],
    parity: &mut [&mut [u8]],
    mut parallelism: DecodeParallelism,
) -> Result<(), Error> {
    use smallvec::SmallVec;

    if let [output] = parity {
        return leopard_gf16_encode_single_parity_par(data, output, parallelism);
    }

    let shard_size = data.first().ok_or(Error::TooFewDataShards)?.len();
    let chunk_bytes = 2 * super::leopard_gf16::WORK_SIZE16;
    const DEFAULT_MIN_SHARD_BYTES: usize = 256 * 1024;
    let min_shard_bytes = if parallelism.min_shard_bytes == 0 {
        DEFAULT_MIN_SHARD_BYTES
    } else {
        parallelism.min_shard_bytes
    };
    // Limit per-job view storage and keep each full FFT workspace within
    // the existing per-thread encoder cache budget.
    if data.len() <= 64
        && (2..=16).contains(&parity.len())
        && shard_size > chunk_bytes
        && shard_size >= min_shard_bytes
        && parallelism.max_jobs != 1
    {
        validate_leopard_shard_len(shard_size)?;
        let full_chunks = shard_size / chunk_bytes;
        if full_chunks >= 2
            && !shard_size.is_multiple_of(chunk_bytes)
            && parallelism.min_job_bytes < chunk_bytes
            && full_chunks.is_multiple_of(parallelism.job_limit().min(full_chunks))
        {
            // Give the tail job a full chunk when the full chunks divide evenly.
            parallelism.min_job_bytes = chunk_bytes;
        }
        let mut outputs: SmallVec<[DecodeOutput<'_>; 16]> = parity
            .iter_mut()
            .enumerate()
            .map(|(index, output)| (data.len() + index, &mut **output))
            .collect();
        if let Some(result) = parallelism.reconstruct_in_parallel(
            shard_size,
            chunk_bytes,
            DEFAULT_MIN_SHARD_BYTES,
            &mut outputs,
            |start, end, group| {
                let inputs: SmallVec<[&[u8]; 64]> =
                    data.iter().map(|input| &input[start..end]).collect();
                leopard_gf16_encode(inputs.len(), group.len(), &inputs, group)
            },
        ) {
            return result;
        }
    }

    leopard_gf16_encode(data.len(), parity.len(), data, parity)
}

// Zero thresholds preserve the default GF8 and GF16 FFT scheduling.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DecodeParallelism {
    #[cfg(feature = "std")]
    max_jobs: usize,
    #[cfg(feature = "std")]
    min_shard_bytes: usize,
    #[cfg(feature = "std")]
    min_job_bytes: usize,
}

impl From<super::CodecOptions> for DecodeParallelism {
    fn from(options: super::CodecOptions) -> Self {
        #[cfg(feature = "std")]
        if options.codec_family != CodecFamily::Classic {
            let env = super::ParallelPolicy {
                max_jobs: 0,
                min_parallel_shard_bytes: 0,
                min_bytes_per_job: 0,
                l2_cache_bytes: 0,
            }
            .with_env_overrides();
            let configured = |value, fallback| if value == 0 { fallback } else { value };
            return Self {
                max_jobs: configured(options.max_parallel_jobs, env.max_jobs),
                min_shard_bytes: configured(
                    options.min_parallel_shard_bytes,
                    env.min_parallel_shard_bytes,
                ),
                min_job_bytes: configured(options.min_bytes_per_job, env.min_bytes_per_job),
            };
        }
        #[cfg(not(feature = "std"))]
        let _ = options;
        Self::default()
    }
}

// Actual recovery destinations in ascending shard order. Unrequested
// erasures are described by the separate presence mask.
pub(crate) type DecodeOutput<'a> = (usize, &'a mut [u8]);

#[cfg(test)]
pub(super) fn indexed_test_outputs<'a>(
    present: &[bool],
    outputs: &'a mut [&mut [u8]],
) -> Result<smallvec::SmallVec<[DecodeOutput<'a>; 32]>, Error> {
    if outputs.len() != present.len() {
        return Err(Error::IncorrectShardSize);
    }
    Ok(outputs
        .iter_mut()
        .zip(present)
        .enumerate()
        .filter(|(_, (output, present))| !**present && !output.is_empty())
        .map(|(index, (output, _))| (index, &mut **output))
        .collect())
}

#[cfg(feature = "std")]
impl DecodeParallelism {
    fn job_limit(self) -> usize {
        let workers = rayon::current_num_threads();
        if self.max_jobs == 0 {
            workers
        } else {
            self.max_jobs.min(workers)
        }
    }

    pub(super) fn can_verify_gf16_in_stripes(self, stripe_len: usize) -> bool {
        if self.max_jobs == 1 {
            return true;
        }
        let chunk = 2 * super::leopard_gf16::WORK_SIZE16;
        let min_chunks = self.min_job_bytes.div_ceil(chunk).max(1);
        self.min_shard_bytes <= stripe_len && self.job_limit() <= stripe_len / chunk / min_chunks
    }

    pub(super) fn parity_comparison_jobs(self, shard_size: usize) -> usize {
        let minimum = (1024 * 1024)
            .max(self.min_shard_bytes)
            .max(self.min_job_bytes);
        if self.max_jobs == 1 || shard_size < minimum {
            1
        } else {
            self.job_limit()
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn reconstruct_in_parallel(
        self,
        shard_bytes: usize,
        chunk_bytes: usize,
        default_min_shard_bytes: usize,
        outputs: &mut [DecodeOutput<'_>],
        run: impl Fn(usize, usize, &mut [&mut [u8]]) -> Result<(), Error> + Sync + Send,
    ) -> Option<Result<(), Error>> {
        use rayon::prelude::*;
        use smallvec::SmallVec;

        let min_shard_bytes = if self.min_shard_bytes == 0 {
            default_min_shard_bytes
        } else {
            self.min_shard_bytes
        };
        let min_job_bytes = self.min_job_bytes.max(1);
        let chunks = shard_bytes.div_ceil(chunk_bytes);
        let jobs_by_size = shard_bytes / min_job_bytes;
        if self.max_jobs == 1 || shard_bytes < min_shard_bytes || chunks < 2 || jobs_by_size < 2 {
            return None;
        }

        let mut jobs = self.job_limit().min(chunks);
        let mut min_full_chunks = 0;
        let mut extra_chunks = 0;
        if min_job_bytes > 1 {
            let full_chunks = shard_bytes / chunk_bytes;
            let tail_bytes = shard_bytes % chunk_bytes;
            min_full_chunks = min_job_bytes.div_ceil(chunk_bytes);
            let last_job_chunks = min_job_bytes
                .saturating_sub(tail_bytes)
                .div_ceil(chunk_bytes);
            // Reserve enough full chunks for each job. The final job may
            // count the short tail toward its minimum.
            jobs = jobs.min(1 + (full_chunks - last_job_chunks) / min_full_chunks);
            extra_chunks = full_chunks - last_job_chunks - (jobs - 1) * min_full_chunks;
        }
        if jobs < 2 {
            return None;
        }
        let default_group_bytes = chunks.div_ceil(jobs).saturating_mul(chunk_bytes);

        if min_full_chunks == 0
            && let [(_, output)] = outputs
        {
            return Some(
                output
                    .par_chunks_mut(default_group_bytes)
                    .enumerate()
                    .try_for_each(|(index, output)| {
                        let start = index * default_group_bytes;
                        run(start, start + output.len(), &mut [output])
                    }),
            );
        }

        let (regular_chunks, larger_jobs) = if min_full_chunks == 0 {
            (0, 0)
        } else {
            (min_full_chunks + extra_chunks / jobs, extra_chunks % jobs)
        };
        if let [(_, output)] = outputs {
            let regular_bytes = regular_chunks * chunk_bytes;
            let larger_bytes = regular_bytes.saturating_add(chunk_bytes);
            let larger_span = larger_jobs * larger_bytes;
            let regular_span = (jobs - 1 - larger_jobs) * regular_bytes;
            let (larger, remaining) = output.split_at_mut(larger_span);
            let (regular, tail) = remaining.split_at_mut(regular_span);
            let larger = larger
                .par_chunks_mut(larger_bytes)
                .enumerate()
                .map(|(index, output)| (index * larger_bytes, output));
            let regular = regular
                .par_chunks_mut(regular_bytes)
                .enumerate()
                .map(|(index, output)| (larger_span + index * regular_bytes, output));
            let tail = rayon::iter::once((larger_span + regular_span, tail));
            return Some(
                larger
                    .chain(regular)
                    .chain(tail)
                    .try_for_each(|(start, output)| {
                        run(start, start + output.len(), &mut [output])
                    }),
            );
        }

        const INLINE_JOBS: usize = 4;
        const INLINE_OUTPUTS: usize = 8;
        let output_count = outputs.len();
        let mut remaining: SmallVec<[_; INLINE_OUTPUTS]> = outputs
            .iter_mut()
            .map(|(_, output)| &mut **output)
            .collect();
        // The default group width can produce fewer groups than the job limit.
        let group_count = if min_full_chunks == 0 {
            shard_bytes.div_ceil(default_group_bytes)
        } else {
            jobs
        };
        let mut groups: SmallVec<[_; INLINE_JOBS]> = SmallVec::with_capacity(group_count);
        let mut slices: SmallVec<[_; INLINE_JOBS * INLINE_OUTPUTS]> =
            SmallVec::with_capacity(group_count.saturating_mul(output_count));
        let mut start = 0;
        while start < shard_bytes {
            let index = groups.len();
            let end = if min_full_chunks == 0 {
                start.saturating_add(default_group_bytes).min(shard_bytes)
            } else if index + 1 == jobs {
                shard_bytes
            } else {
                let group_chunks = regular_chunks + usize::from(index < larger_jobs);
                start + group_chunks * chunk_bytes
            };
            slices.extend(remaining.iter_mut().map(|remaining| {
                let (head, tail) = core::mem::take(remaining).split_at_mut(end - start);
                *remaining = tail;
                head
            }));
            groups.push((start, end));
            start = end;
        }
        Some(if output_count == 0 {
            groups
                .par_iter()
                .try_for_each(|&(start, end)| run(start, end, &mut []))
        } else {
            groups
                .par_iter()
                .zip(slices.par_chunks_mut(output_count))
                .try_for_each(|(&(start, end), outputs)| run(start, end, outputs))
        })
    }
}

pub(super) type EncodeShards = fn(usize, usize, &[&[u8]], &mut [&mut [u8]]) -> Result<(), Error>;

impl DecodeParallelism {
    // The decoder has validated the input data and output lengths. Present
    // parity is read-only even if the caller supplied a destination view.
    pub(super) fn regenerate_parity(
        self,
        input_data: &[Option<&[u8]>],
        parity_count: usize,
        outputs: &mut [DecodeOutput<'_>],
        chunk_bytes: usize,
        min_shard_bytes: usize,
        encode: EncodeShards,
    ) -> Result<(), Error> {
        use smallvec::SmallVec;

        let data: SmallVec<[&[u8]; 64]> = input_data
            .iter()
            .copied()
            .collect::<Option<_>>()
            .ok_or(Error::TooFewShardsPresent)?;
        #[cfg(not(feature = "std"))]
        let _ = (self, chunk_bytes, min_shard_bytes);
        #[cfg(feature = "std")]
        if data[0].len() > chunk_bytes && self.max_jobs != 1 {
            let indices: SmallVec<[usize; 32]> = outputs
                .iter()
                .map(|(index, _)| index - data.len())
                .collect();
            if let Some(result) = self.reconstruct_in_parallel(
                data[0].len(),
                chunk_bytes,
                min_shard_bytes,
                outputs,
                |start, end, group| {
                    let chunk_data: SmallVec<[&[u8]; 64]> =
                        data.iter().map(|input| &input[start..end]).collect();
                    let mut chunk_parity = SmallVec::<[&mut [u8]; 32]>::with_capacity(parity_count);
                    chunk_parity.resize_with(parity_count, || &mut []);
                    for (&index, output) in indices.iter().zip(group) {
                        chunk_parity[index] = output;
                    }
                    encode(
                        chunk_data.len(),
                        chunk_parity.len(),
                        &chunk_data,
                        &mut chunk_parity,
                    )
                },
            ) {
                return result;
            }
        }
        let mut parity = SmallVec::<[&mut [u8]; 32]>::with_capacity(parity_count);
        parity.resize_with(parity_count, || &mut []);
        for (index, output) in outputs {
            parity[*index - data.len()] = output;
        }
        encode(data.len(), parity.len(), &data, &mut parity)
    }
}

/// Recover missing Leopard GF16 shards from byte shard views.
pub(crate) fn leopard_gf16_reconstruct(
    present: &[bool],
    outputs: &mut [DecodeOutput<'_>],
    input_data: &[Option<&[u8]>],
    data_shards: usize,
    parity_shards: usize,
    parallelism: DecodeParallelism,
) -> Result<(), Error> {
    if parity_shards == 1 {
        return reconstruct_gf16_single_parity(
            present,
            outputs,
            input_data,
            data_shards,
            parallelism,
        );
    }

    let tables = super::leopard_gf16::init_leopard_gf16_tables();
    super::leopard_gf16::decode::reconstruct_with_tables16_with_options(
        present,
        outputs,
        input_data,
        data_shards,
        parity_shards,
        tables,
        parallelism,
    )
}

fn reconstruct_gf16_single_parity(
    present: &[bool],
    outputs: &mut [DecodeOutput<'_>],
    input_data: &[Option<&[u8]>],
    data_shards: usize,
    parallelism: DecodeParallelism,
) -> Result<(), Error> {
    use super::leopard_gf16::ops::{SHORT_XOR_SHARD_BYTES, xor_three_shards, xor_two_shards};

    let shard_size = super::reconstruct::validate_leopard_decode_buffers(
        present,
        outputs,
        input_data,
        data_shards,
        1,
    )?;
    let Some(&(missing, _)) = outputs.first() else {
        return Ok(());
    };

    // Validation guarantees one erasure and a byte view for every survivor.
    if SHORT_XOR_SHARD_BYTES.contains(&shard_size) && matches!(data_shards, 2 | 3) {
        let survivor = |index: usize| {
            input_data[index + usize::from(index >= missing)].expect("validated surviving shard")
        };
        let output = &mut *outputs[0].1;
        let (a, b) = (survivor(0), survivor(1));
        if data_shards == 2 {
            xor_two_shards(output, a, b);
        } else {
            xor_three_shards(output, a, b, survivor(2));
        }
        return Ok(());
    }

    let inputs = input_data[..missing]
        .iter()
        .chain(&input_data[missing + 1..])
        .copied();
    #[cfg(all(feature = "std", target_arch = "x86_64"))]
    if (data_shards == 8 && shard_size >= 8192) || (data_shards == 16 && shard_size >= 16 * 1024) {
        // Every survivor has a byte view. Preserve the exact count for the
        // wide-input XOR kernel in each recovery job.
        return recover_gf16_single_parity_xor(
            inputs.map(|input| input.expect("validated surviving shard")),
            outputs,
            shard_size,
            data_shards,
            parallelism,
        );
    }

    recover_gf16_single_parity_xor(
        inputs.flatten(),
        outputs,
        shard_size,
        data_shards,
        parallelism,
    )
}

fn recover_gf16_single_parity_xor<'a>(
    inputs: impl Iterator<Item = &'a [u8]> + Clone + Send + Sync,
    outputs: &mut [DecodeOutput<'_>],
    shard_size: usize,
    data_shards: usize,
    parallelism: DecodeParallelism,
) -> Result<(), Error> {
    #[cfg(feature = "std")]
    if let Some(result) =
        gf16_single_parity_xor_parallel(&inputs, outputs, shard_size, data_shards, parallelism)
    {
        return result;
    }
    #[cfg(not(feature = "std"))]
    let _ = (shard_size, data_shards, parallelism);
    super::leopard_gf16::ops::xor_shards(inputs, outputs[0].1, 0);
    Ok(())
}

#[cfg(feature = "std")]
fn leopard_gf16_encode_single_parity_par(
    data: &[&[u8]],
    output: &mut [u8],
    parallelism: DecodeParallelism,
) -> Result<(), Error> {
    let shard_size = output.len();
    validate_leopard_shard_len(shard_size)?;
    let mut outputs = [(data.len(), output)];
    if let Some(result) = gf16_single_parity_xor_parallel(
        &data.iter().copied(),
        &mut outputs,
        shard_size,
        data.len(),
        parallelism,
    ) {
        return result;
    }
    super::leopard_gf16::encode::encode_single_parity(data.len(), data, outputs[0].1)
}

#[cfg(feature = "std")]
fn gf16_single_parity_xor_parallel<'a>(
    inputs: &(impl Iterator<Item = &'a [u8]> + Clone + Send + Sync),
    outputs: &mut [DecodeOutput<'_>],
    shard_size: usize,
    data_shards: usize,
    mut parallelism: DecodeParallelism,
) -> Option<Result<(), Error>> {
    use super::leopard_gf16::{WORK_SIZE16, ops::xor_shards};

    let fft_chunk_bytes = 2 * WORK_SIZE16;
    let short_tail = shard_size > fft_chunk_bytes && shard_size < 2 * fft_chunk_bytes;
    let chunk_bytes = if cfg!(target_arch = "x86_64")
        && data_shards == 8
        && (fft_chunk_bytes + 1..=fft_chunk_bytes + fft_chunk_bytes / 4).contains(&shard_size)
    {
        // XOR only needs Leopard byte alignment. Use two nearly equal ranges.
        shard_size.div_ceil(2 * LEOPARD_SHARD_MULTIPLE) * LEOPARD_SHARD_MULTIPLE
    } else if data_shards == 16 && short_tail {
        // Balance a single FFT-sized chunk and its tail without raising
        // the existing two-job limit for this shard size.
        if parallelism.max_jobs != 1 {
            parallelism.max_jobs = 2;
        }
        fft_chunk_bytes / 4
    } else {
        fft_chunk_bytes
    };
    parallelism.reconstruct_in_parallel(shard_size, chunk_bytes, 0, outputs, |start, _, group| {
        #[cfg(target_arch = "aarch64")]
        if data_shards == 8 && group[0].len() == fft_chunk_bytes {
            // Use the existing eight-input kernel on each 16 KiB tile.
            const TILE_BYTES: usize = 16 * 1024;
            for (index, tile) in group[0].chunks_mut(TILE_BYTES).enumerate() {
                xor_shards(inputs.clone(), tile, start + index * TILE_BYTES);
            }
            return Ok(());
        }
        xor_shards(inputs.clone(), group[0], start);
        Ok(())
    })
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod auto_activation_tests {
    use super::{CodecFamily, LeopardMode, max_total_shards_for_family, resolve_codec_family};
    use crate::{galois_8, galois_16};

    // Resolution helper for the common case: an untouched `Classic` request on a
    // byte-oriented field, which is where auto-selection actually applies.
    fn resolve(mode: LeopardMode, total: usize, parity: usize) -> CodecFamily {
        resolve_codec_family(CodecFamily::Classic, mode, true, total, parity)
    }

    #[test]
    fn disabled_is_always_classic() {
        for &(total, parity) in &[(2usize, 1usize), (256, 1), (257, 1), (65536, 4)] {
            assert_eq!(
                resolve(LeopardMode::Disabled, total, parity),
                CodecFamily::Classic
            );
        }
    }

    #[test]
    fn as_needed_switches_to_gf16_past_256() {
        assert_eq!(resolve(LeopardMode::AsNeeded, 2, 1), CodecFamily::Classic);
        assert_eq!(resolve(LeopardMode::AsNeeded, 256, 1), CodecFamily::Classic);
        assert_eq!(
            resolve(LeopardMode::AsNeeded, 257, 1),
            CodecFamily::LeopardGF16
        );
        assert_eq!(
            resolve(LeopardMode::AsNeeded, 65536, 4),
            CodecFamily::LeopardGF16
        );
    }

    #[test]
    fn prefer_gf16_is_always_gf16() {
        assert_eq!(
            resolve(LeopardMode::PreferGF16, 2, 1),
            CodecFamily::LeopardGF16
        );
        assert_eq!(
            resolve(LeopardMode::PreferGF16, 256, 1),
            CodecFamily::LeopardGF16
        );
        assert_eq!(
            resolve(LeopardMode::PreferGF16, 65536, 4),
            CodecFamily::LeopardGF16
        );
    }

    #[test]
    fn prefer_leopard_uses_gf8_only_when_small_and_low_parity() {
        // total <= 256 and parity <= 128 -> GF8
        assert_eq!(
            resolve(LeopardMode::PreferLeopard, 256, 128),
            CodecFamily::LeopardGF8
        );
        assert_eq!(
            resolve(LeopardMode::PreferLeopard, 6, 2),
            CodecFamily::LeopardGF8
        );
        // parity > 128 -> GF16 (D5: avoid configs that construct as GF8 but can't encode)
        assert_eq!(
            resolve(LeopardMode::PreferLeopard, 256, 129),
            CodecFamily::LeopardGF16
        );
        // total > 256 -> GF16
        assert_eq!(
            resolve(LeopardMode::PreferLeopard, 257, 1),
            CodecFamily::LeopardGF16
        );
    }

    #[test]
    fn explicit_family_is_never_rewritten() {
        for mode in [
            LeopardMode::AsNeeded,
            LeopardMode::PreferGF16,
            LeopardMode::PreferLeopard,
        ] {
            assert_eq!(
                resolve_codec_family(CodecFamily::LeopardGF8, mode, true, 10, 2),
                CodecFamily::LeopardGF8
            );
            assert_eq!(
                resolve_codec_family(CodecFamily::LeopardGF16, mode, true, 10, 2),
                CodecFamily::LeopardGF16
            );
        }
    }

    #[test]
    fn non_byte_field_ignores_mode() {
        // A non-byte-oriented field (e.g. GF(2^16) element = 2 bytes) never
        // auto-activates Leopard; the request stays Classic.
        assert_eq!(
            resolve_codec_family(CodecFamily::Classic, LeopardMode::PreferGF16, false, 300, 4),
            CodecFamily::Classic
        );
    }

    #[test]
    fn family_aware_caps() {
        // Classic caps at the field order; Leopard caps by family regardless of F::ORDER.
        assert_eq!(
            max_total_shards_for_family::<galois_8::Field>(CodecFamily::Classic),
            256
        );
        assert_eq!(
            max_total_shards_for_family::<galois_16::Field>(CodecFamily::Classic),
            65536
        );
        // Leopard runs on the GF(2^8) field (F::ORDER = 256) but GF16 allows 65536.
        assert_eq!(
            max_total_shards_for_family::<galois_8::Field>(CodecFamily::LeopardGF8),
            256
        );
        assert_eq!(
            max_total_shards_for_family::<galois_8::Field>(CodecFamily::LeopardGF16),
            65536
        );
    }
}

#[cfg(all(test, feature = "std"))]
mod leopard_work_cache_budget_tests {
    use super::{LEOPARD_MAX_CACHED_WORK_BYTES, leopard_work_cache_fits};

    #[test]
    fn workspace_budget_includes_scratch_and_saturates_on_overflow() {
        assert!(leopard_work_cache_fits(LEOPARD_MAX_CACHED_WORK_BYTES, 0));
        assert!(!leopard_work_cache_fits(LEOPARD_MAX_CACHED_WORK_BYTES, 1));
        assert!(!leopard_work_cache_fits(usize::MAX, usize::MAX));
    }
}

#[cfg(all(test, feature = "std"))]
mod decode_parallelism_tests {
    use super::*;

    #[test]
    fn fft_groups_respect_thresholds_and_account_for_a_short_tail() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap();
        let chunk = 64 * 1024;
        let size = 8 * chunk + 64;
        let policy = DecodeParallelism {
            max_jobs: 4,
            min_shard_bytes: 0,
            min_job_bytes: 0,
        };
        pool.install(|| {
            let mut data = vec![0; size];
            let count = |policy: DecodeParallelism, minimum, data: &mut [u8]| {
                let calls = AtomicUsize::new(0);
                let result = policy.reconstruct_in_parallel(
                    size,
                    chunk,
                    minimum,
                    &mut [(0, data)],
                    |start, end, outputs| {
                        assert_eq!(start % chunk, 0);
                        assert!(end == size || end.is_multiple_of(chunk));
                        assert!(end - start >= policy.min_job_bytes);
                        assert_eq!(end - start, outputs[0].len());
                        outputs[0].fill(1);
                        calls.fetch_add(1, Ordering::Relaxed);
                        Ok(())
                    },
                );
                result
                    .transpose()
                    .unwrap()
                    .map(|()| calls.load(Ordering::Relaxed))
            };
            assert_eq!(count(policy, size + 1, &mut data), None);
            assert_eq!(count(policy, 0, &mut data), Some(3));
            assert!(data.iter().all(|&byte| byte == 1));
            data.fill(0);
            assert_eq!(
                count(
                    DecodeParallelism {
                        min_shard_bytes: size + 1,
                        ..policy
                    },
                    0,
                    &mut data
                ),
                None
            );
            assert_eq!(
                count(
                    DecodeParallelism {
                        min_job_bytes: size / 2 + 1,
                        ..policy
                    },
                    0,
                    &mut data
                ),
                None
            );
            assert_eq!(
                count(
                    DecodeParallelism {
                        min_job_bytes: 4 * chunk,
                        ..policy
                    },
                    0,
                    &mut data
                ),
                Some(2)
            );
            assert_eq!(
                count(
                    DecodeParallelism {
                        min_shard_bytes: size,
                        min_job_bytes: 2 * chunk,
                        ..policy
                    },
                    size + 1,
                    &mut data
                ),
                Some(4)
            );
            assert!(data.iter().all(|&byte| byte == 1));

            let size = 9 * chunk + 64;
            let policy = DecodeParallelism {
                min_job_bytes: 2 * chunk,
                ..policy
            };
            for output_count in [0, 1, 2, 5] {
                let mut data = vec![vec![0xff; size]; output_count];
                let mut outputs: Vec<_> = data
                    .iter_mut()
                    .enumerate()
                    .map(|(index, shard)| (index, shard.as_mut_slice()))
                    .collect();
                let calls = AtomicUsize::new(0);
                let result = policy.reconstruct_in_parallel(
                    size,
                    chunk,
                    0,
                    &mut outputs,
                    |start, end, outputs| {
                        assert!(end - start >= policy.min_job_bytes);
                        assert_eq!(outputs.len(), output_count);
                        for (index, output) in outputs.iter_mut().enumerate() {
                            assert_eq!(output.len(), end - start);
                            output.fill((start / chunk + index) as u8);
                        }
                        calls.fetch_add(1, Ordering::Relaxed);
                        Ok(())
                    },
                );
                assert_eq!(result, Some(Ok(())));
                assert_eq!(calls.load(Ordering::Relaxed), 4);
                for (index, shard) in data.iter().enumerate() {
                    for (tile, expected) in shard.chunks(chunk).zip([0, 0, 0, 3, 3, 5, 5, 7, 7, 7])
                    {
                        assert!(tile.iter().all(|&byte| byte == expected + index as u8));
                    }
                }
            }
        });
    }
}
