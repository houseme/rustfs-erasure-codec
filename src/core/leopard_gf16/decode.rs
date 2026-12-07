use crate::core::leopard::{DecodeOutput, DecodeParallelism};
extern crate alloc;

use alloc::vec::Vec;
use smallvec::SmallVec;

use crate::errors::Error;

use super::fused::{MAY_NEED_CONVERSION_SCRATCH, needs_conversion_scratch};
use super::ops::{
    fft_dit2_16, fft_dit4_16, fwht16_mtrunc, fwht16_variable, ifft_dit2_16, ifft_dit4_16,
    slice_xor_u16,
};
use super::work::FlatWork16;
use super::{
    FftDit16Plan, IfftDit16Plan, LeopardGf16Tables, MAX_BOUNDED_LOCATOR_ORDER, MODULUS16, ORDER16,
    Stage4Block, WORK_SIZE16, build_ifft_decode_dit16_plan, ceil_pow2, init_leopard_gf16_tables,
};

// At most one workspace is retained per calling/Rayon worker thread. FFT
// schedules are immutable and cached separately; these buffers contain only
// transient shard data and are fully initialized over each active chunk.
#[cfg(feature = "std")]
const MAX_CACHED_DECODE_BYTES: usize = 4 * 1024 * 1024;

#[cfg(feature = "std")]
fn cacheable_decode_size(lanes: usize, chunk_len: usize, needs_scratch: bool) -> bool {
    lanes
        .saturating_add(usize::from(needs_scratch))
        .saturating_mul(chunk_len)
        .saturating_mul(core::mem::size_of::<u16>())
        <= MAX_CACHED_DECODE_BYTES
}

struct DecodeBuffers {
    work: FlatWork16,
    // Only the generic conversion fallback in standard builds needs scratch.
    scratch: Vec<u16>,
}

impl DecodeBuffers {
    fn new(lanes: usize, chunk_len: usize) -> Self {
        Self {
            work: FlatWork16::new(lanes, chunk_len),
            scratch: if needs_conversion_scratch() {
                alloc::vec![0; chunk_len]
            } else {
                Vec::new()
            },
        }
    }

    #[cfg(feature = "std")]
    fn retained_bytes(&self) -> usize {
        self.work.allocated_bytes().saturating_add(
            self.scratch
                .capacity()
                .saturating_mul(core::mem::size_of::<u16>()),
        )
    }
}

#[inline(always)]
fn conversion_scratch(scratch: &mut [u16], size: usize) -> &mut [u16] {
    if MAY_NEED_CONVERSION_SCRATCH && !scratch.is_empty() {
        &mut scratch[..size]
    } else {
        scratch
    }
}

#[cfg(feature = "std")]
thread_local! {
    static DECODE_BUFFER_CACHE: std::cell::RefCell<Option<DecodeBuffers>> =
        const { std::cell::RefCell::new(None) };
}

fn with_decode_buffers<R>(
    lanes: usize,
    chunk_len: usize,
    operation: impl FnOnce(&mut DecodeBuffers) -> R,
) -> R {
    // Decide cache eligibility before allocating. An oversized workspace is
    // still needed for this operation, but is never retained after it finishes.
    #[cfg(feature = "std")]
    let needs_scratch = needs_conversion_scratch();
    #[cfg(feature = "std")]
    let cacheable = cacheable_decode_size(lanes, chunk_len, needs_scratch);
    #[cfg(feature = "std")]
    let mut buffers = if cacheable {
        DECODE_BUFFER_CACHE.with(|cache| {
            cache
                .take()
                .and_then(|mut buffers| {
                    ((!needs_scratch || buffers.scratch.len() >= chunk_len)
                        && buffers.work.repack_decode_lanes(lanes, chunk_len))
                    .then_some(buffers)
                })
                .unwrap_or_else(|| DecodeBuffers::new(lanes, chunk_len))
        })
    } else {
        // An oversized operation must not evict a smaller warm workspace.
        DecodeBuffers::new(lanes, chunk_len)
    };
    #[cfg(not(feature = "std"))]
    let mut buffers = DecodeBuffers::new(lanes, chunk_len);

    // Release the RefCell borrow before computation, so nested operations never
    // borrow an in-use workspace. On panic the local workspace is simply dropped.
    let result = operation(&mut buffers);
    #[cfg(feature = "std")]
    if cacheable && buffers.retained_bytes() <= MAX_CACHED_DECODE_BYTES {
        DECODE_BUFFER_CACHE.with(|cache| *cache.borrow_mut() = Some(buffers));
    }
    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LeopardGf16DecodeDriver {
    pub(crate) data_shards: usize,
    pub(crate) parity_shards: usize,
    pub(crate) shard_size: usize,
    pub(crate) m: usize,
    pub(crate) n: usize,
    pub(crate) work_size: usize,
    pub(crate) chunk_size: usize,
}

pub(crate) fn build_leopard_gf16_decode_driver(
    data_shards: usize,
    parity_shards: usize,
    shard_size: usize,
) -> Result<LeopardGf16DecodeDriver, Error> {
    if shard_size == 0 || !shard_size.is_multiple_of(64) {
        return Err(Error::IncorrectShardSize);
    }
    let _tables = init_leopard_gf16_tables();

    let m = ceil_pow2(parity_shards.max(1));
    if m > MODULUS16 {
        return Err(Error::TooManyShards);
    }
    let work_size = m.checked_add(data_shards).ok_or(Error::TooManyShards)?;
    if work_size > super::ORDER16 {
        return Err(Error::TooManyShards);
    }
    let n = ceil_pow2(work_size);

    Ok(LeopardGf16DecodeDriver {
        data_shards,
        parity_shards,
        shard_size,
        m,
        n,
        work_size,
        chunk_size: WORK_SIZE16,
    })
}

#[cfg(all(
    target_arch = "aarch64",
    any(not(feature = "std"), target_endian = "little")
))]
#[inline(always)]
fn mul_locator_mod16(a: u16, b: u16) -> u16 {
    let product = u32::from(a) * u32::from(b);
    // 2^16 is 1 modulo 65535; the folded sum is at most 131069.
    let folded = (product & 0xffff) + (product >> 16);
    if folded >= 0xffff {
        (folded - 0xffff) as u16
    } else {
        folded as u16
    }
}

fn mark_locator_erasures(
    err_locs: &mut [u16],
    missing_parity: &[usize],
    missing_data: &[usize],
    driver: &LeopardGf16DecodeDriver,
) {
    for &shard_idx in missing_parity {
        let pos = shard_idx - driver.data_shards;
        err_locs[pos] = 1;
    }

    err_locs[driver.parity_shards..driver.m].fill(1);

    for &shard_idx in missing_data {
        err_locs[driver.m + shard_idx] = 1;
    }
}

#[allow(clippy::needless_range_loop)]
#[inline]
fn scale_error_locs16(err_locs: &mut [u16; ORDER16], log_walsh: &[u16; ORDER16]) {
    #[cfg(all(target_arch = "aarch64", not(feature = "std")))]
    for i in 0..super::ORDER16 {
        err_locs[i] = mul_locator_mod16(err_locs[i], log_walsh[i]);
    }
    #[cfg(any(not(target_arch = "aarch64"), feature = "std"))]
    for i in 0..super::ORDER16 {
        if err_locs[i] == 0 {
            continue;
        }
        let product = (err_locs[i] as u64 * log_walsh[i] as u64) % MODULUS16 as u64;
        err_locs[i] = product as u16;
    }
}

#[cfg(all(target_arch = "aarch64", target_endian = "little"))]
#[inline(never)]
fn scale_wide_error_locs16(err_locs: &mut [u16; ORDER16], log_walsh: &[u16; ORDER16]) {
    // Zero needs no special case, so LLVM can vectorize the full product pass.
    for (value, &factor) in err_locs.iter_mut().zip(log_walsh) {
        *value = mul_locator_mod16(*value, factor);
    }
}

#[cfg(any(feature = "std", test))]
fn compute_error_locs16(
    missing_parity: &[usize],
    missing_data: &[usize],
    driver: &LeopardGf16DecodeDriver,
    tables: &LeopardGf16Tables,
) -> [u16; super::ORDER16] {
    let mut err_locs = [0; ORDER16];
    fill_full_error_locs16(&mut err_locs, missing_parity, missing_data, driver, tables);
    err_locs
}

fn fill_full_error_locs16(
    err_locs: &mut [u16; ORDER16],
    missing_parity: &[usize],
    missing_data: &[usize],
    driver: &LeopardGf16DecodeDriver,
    tables: &LeopardGf16Tables,
) {
    mark_locator_erasures(err_locs, missing_parity, missing_data, driver);

    #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
    if driver.work_size > MAX_BOUNDED_LOCATOR_ORDER {
        super::ops::fwht16_wide_neon(err_locs, driver.work_size);
        scale_wide_error_locs16(err_locs, &tables.log_walsh);
        super::ops::fwht16_wide_neon(err_locs, ORDER16);
        return;
    }

    fwht16_mtrunc(err_locs, ORDER16, driver.work_size);
    scale_error_locs16(err_locs, &tables.log_walsh);
    fwht16_variable(err_locs);
}

#[inline(never)]
fn fill_bounded_error_locs16(
    work: &mut [u16],
    missing_parity: &[usize],
    missing_data: &[usize],
    driver: &LeopardGf16DecodeDriver,
    tables: &LeopardGf16Tables,
) {
    // All consumed locators and erasures are below n. Their XOR stays in
    // that prefix, so the convolution only needs the n-point Walsh basis.
    #[cfg(feature = "std")]
    let (err_locs, spectrum) = (
        &mut work[..driver.n],
        tables.normalized_bounded_spectrum(driver.n),
    );
    #[cfg(not(feature = "std"))]
    let (err_locs, spectrum) = {
        let (err_locs, scratch) = work.split_at_mut(driver.n);
        let spectrum = &mut scratch[..driver.n];
        spectrum.copy_from_slice(&tables.log_lut[..driver.n]);
        spectrum[0] = 0;
        fwht16_variable(spectrum);
        (err_locs, spectrum)
    };
    mark_locator_erasures(err_locs, missing_parity, missing_data, driver);
    fwht16_variable(err_locs);
    #[cfg(not(feature = "std"))]
    let shift = driver.n.trailing_zeros();
    for (value, &factor) in err_locs.iter_mut().zip(spectrum.iter()) {
        // std cached the inverse normalization with the shared spectrum.
        #[cfg(not(feature = "std"))]
        let factor = factor.rotate_right(shift);
        let product = u32::from(*value) * u32::from(factor);
        *value = (product % MODULUS16 as u32) as u16;
    }
    fwht16_variable(err_locs);
}

/// The erasure-pattern-dependent part of a GF(2^16) Leopard decode: the error
/// locator and the IFFT/FFT schedules. Cold locator construction is a fixed
/// cost that can dominate small-shard reconstruction.
///
/// It is a pure function of `(data_shards, parity_shards, present)` and the
/// global tables — **not** of `shard_size` (the schedules use `driver.n` /
/// `driver.work_size`, which derive only from the shard counts). So it can be
/// memoised across every reconstruct that shares the same shard configuration
/// and erasure pattern (e.g. a degraded array recovering many objects behind the
/// same missing disks), which is what [`decode_plan_for`] does.
pub(crate) struct LeopardGf16DecodePlan {
    err_locs: SmallVec<[u16; INLINE_LOCATOR_ELEMENTS]>,
    input_count: usize,
    ifft_plan: IfftDit16Plan,
    fft_plan: FftDit16Plan,
}

#[cfg(feature = "std")]
impl LeopardGf16DecodePlan {
    fn retained_bytes(&self) -> usize {
        let locator_bytes = if self.err_locs.spilled() {
            self.err_locs.capacity() * core::mem::size_of::<u16>()
        } else {
            0
        };
        core::mem::size_of::<Self>()
            + locator_bytes
            + (self.ifft_plan.stage4_blocks.capacity() + self.fft_plan.stage4_blocks.capacity())
                * core::mem::size_of::<super::Stage4Block>()
    }
}

#[cfg(feature = "std")]
const INLINE_ERASURE_INDICES: usize = 8;
#[cfg(feature = "std")]
const INLINE_PRESENCE: usize = 256;

#[cfg(feature = "std")]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum DecodeErasures<Indices, Presence, Bitmap> {
    Sparse(Indices, Indices),
    Dense(Presence),
    Packed(Bitmap),
}

#[cfg(feature = "std")]
type DecodePlanKey = (
    usize,
    usize,
    DecodeErasures<
        SmallVec<[usize; INLINE_ERASURE_INDICES]>,
        SmallVec<[bool; INLINE_PRESENCE]>,
        Box<[u64]>,
    >,
);
#[cfg(feature = "std")]
type BorrowedDecodePlanKey<'a> = (
    usize,
    usize,
    DecodeErasures<&'a [usize], &'a [bool], &'a [u64]>,
);

#[cfg(feature = "std")]
fn borrowed_decode_key(key: &DecodePlanKey) -> BorrowedDecodePlanKey<'_> {
    let erasures = match &key.2 {
        DecodeErasures::Sparse(parity, data) => {
            DecodeErasures::Sparse(parity.as_slice(), data.as_slice())
        }
        DecodeErasures::Dense(present) => DecodeErasures::Dense(present.as_slice()),
        DecodeErasures::Packed(words) => DecodeErasures::Packed(words.as_ref()),
    };
    (key.0, key.1, erasures)
}

#[cfg(feature = "std")]
fn own_decode_key((data, parity, erasures): BorrowedDecodePlanKey<'_>) -> DecodePlanKey {
    let erasures = match erasures {
        DecodeErasures::Sparse(missing_parity, missing_data) => DecodeErasures::Sparse(
            SmallVec::from_slice(missing_parity),
            SmallVec::from_slice(missing_data),
        ),
        DecodeErasures::Dense(present) => DecodeErasures::Dense(SmallVec::from_slice(present)),
        DecodeErasures::Packed(words) => DecodeErasures::Packed(words.into()),
    };
    (data, parity, erasures)
}

#[cfg(feature = "std")]
const BITMAP_WORD_BITS: usize = u64::BITS as usize;
#[cfg(feature = "std")]
const SMALL_BITMAP_WORDS: usize = 64;

#[cfg(feature = "std")]
fn pack_erasures(words: &mut [u64], missing_parity: &[usize], missing_data: &[usize]) {
    for &index in missing_parity.iter().chain(missing_data) {
        words[index / BITMAP_WORD_BITS] |= 1 << (index % BITMAP_WORD_BITS);
    }
}

#[cfg(feature = "std")]
type PendingDecodePlan = std::sync::OnceLock<alloc::sync::Arc<LeopardGf16DecodePlan>>;

#[cfg(feature = "std")]
const MAX_PENDING_DECODE_PLANS: usize = 16;
#[cfg(feature = "std")]
const MAX_PENDING_DECODE_KEY_BYTES: usize = 128 * 1024;

#[cfg(feature = "std")]
struct PendingPlan {
    key: DecodePlanKey,
    value: alloc::sync::Weak<PendingDecodePlan>,
}

#[cfg(feature = "std")]
fn decode_key_bytes(key: &DecodePlanKey) -> usize {
    fn heap_bytes<A: smallvec::Array>(values: &SmallVec<A>) -> usize {
        if values.spilled() {
            values
                .capacity()
                .saturating_mul(core::mem::size_of::<A::Item>())
        } else {
            0
        }
    }
    let bytes = match &key.2 {
        DecodeErasures::Sparse(parity, data) => heap_bytes(parity).saturating_add(heap_bytes(data)),
        DecodeErasures::Dense(present) => heap_bytes(present),
        DecodeErasures::Packed(words) => core::mem::size_of_val(words.as_ref()),
    };
    core::mem::size_of::<DecodePlanKey>().saturating_add(bytes)
}

/// Charge keys and plan-owned storage while keeping independent callers' Arc
/// lifetimes outside the cache budget. LRU bookkeeping and allocator overhead
/// are excluded, as with the Classic inverse-cache accounting.
#[cfg(feature = "std")]
struct DecodePlanCache {
    entries: hashlink::LruCache<DecodePlanKey, (alloc::sync::Arc<LeopardGf16DecodePlan>, usize)>,
    retained_bytes: usize,
    max_bytes: usize,
    pending: Vec<PendingPlan>,
}

#[cfg(feature = "std")]
struct SharedDecodePlanCache {
    hash_builder: hashlink::DefaultHashBuilder,
    cache: parking_lot::Mutex<DecodePlanCache>,
}

#[cfg(feature = "std")]
impl DecodePlanCache {
    fn with_hasher(max_bytes: usize, hash_builder: hashlink::DefaultHashBuilder) -> Self {
        Self {
            entries: hashlink::LruCache::with_hasher(16, hash_builder),
            retained_bytes: 0,
            max_bytes,
            pending: Vec::new(),
        }
    }

    fn get_hashed(
        &mut self,
        hash: u64,
        requested: BorrowedDecodePlanKey<'_>,
    ) -> Option<alloc::sync::Arc<LeopardGf16DecodePlan>> {
        use hashlink::linked_hash_map::RawEntryMut;

        match self
            .entries
            .raw_entry_mut()
            .from_hash(hash, |key| borrowed_decode_key(key) == requested)
        {
            RawEntryMut::Occupied(mut entry) => {
                entry.to_back();
                Some(entry.get().0.clone())
            }
            RawEntryMut::Vacant(_) => None,
        }
    }

    fn pending_for(&mut self, key: &DecodePlanKey) -> Option<alloc::sync::Arc<PendingDecodePlan>> {
        use alloc::sync::Arc;

        // A panicking initializer drops its strong reference. Existing waiters
        // can retry the same cell. Abandoned weak registrations are pruned here.
        self.pending.retain(|entry| entry.value.strong_count() != 0);
        if let Some(value) = self
            .pending
            .iter()
            .find(|entry| entry.key == *key)
            .and_then(|entry| entry.value.upgrade())
        {
            return Some(value);
        }
        let used: usize = self
            .pending
            .iter()
            .map(|entry| decode_key_bytes(&entry.key))
            .sum();
        if self.pending.len() >= MAX_PENDING_DECODE_PLANS
            || used.saturating_add(decode_key_bytes(key)) > MAX_PENDING_DECODE_KEY_BYTES
        {
            return None;
        }
        let key = key.clone();
        // SmallVec cloning can grow spilled capacity. Charge the owned key
        // before installing its registration, including that actual capacity.
        if used.saturating_add(decode_key_bytes(&key)) > MAX_PENDING_DECODE_KEY_BYTES {
            return None;
        }
        let value = Arc::new(PendingDecodePlan::new());
        self.pending.push(PendingPlan {
            key,
            value: Arc::downgrade(&value),
        });
        Some(value)
    }

    fn finish_pending(&mut self, value: &alloc::sync::Arc<PendingDecodePlan>) {
        self.pending
            .retain(|entry| entry.value.as_ptr() != alloc::sync::Arc::as_ptr(value));
    }

    fn insert_hashed(
        &mut self,
        hash: u64,
        key: DecodePlanKey,
        plan: alloc::sync::Arc<LeopardGf16DecodePlan>,
    ) -> alloc::sync::Arc<LeopardGf16DecodePlan> {
        use hashlink::linked_hash_map::RawEntryMut;

        // Another caller may have completed the same plan while this one built
        // outside the lock. Reuse its entry and account for it only once.
        if let Some(existing) = self.get_hashed(hash, borrowed_decode_key(&key)) {
            return existing;
        }
        let key_bytes = decode_key_bytes(&key);
        let Some(bytes) = plan.retained_bytes().checked_add(key_bytes) else {
            return plan;
        };
        if bytes > self.max_bytes {
            return plan;
        }
        while self.entries.len() >= self.entries.capacity()
            || self.retained_bytes > self.max_bytes - bytes
        {
            let (_, (_, removed_bytes)) = self.entries.remove_lru().expect("cache contains a plan");
            self.retained_bytes -= removed_bytes;
        }
        match self
            .entries
            .raw_entry_mut()
            .from_key_hashed_nocheck(hash, &key)
        {
            RawEntryMut::Vacant(entry) => {
                entry.insert_hashed_nocheck(hash, key, (plan.clone(), bytes));
            }
            RawEntryMut::Occupied(mut entry) => {
                entry.to_back();
                return entry.get().0.clone();
            }
        }
        self.retained_bytes += bytes;
        plan
    }
}

#[cfg(feature = "std")]
impl SharedDecodePlanCache {
    fn new(max_bytes: usize) -> Self {
        // The builder is randomly seeded per instance. Cloning it into the LRU
        // keeps every precomputed hash consistent with the LRU's own.
        let hash_builder = hashlink::DefaultHashBuilder::default();
        Self {
            cache: parking_lot::Mutex::new(DecodePlanCache::with_hasher(
                max_bytes,
                hash_builder.clone(),
            )),
            hash_builder,
        }
    }

    #[inline]
    fn get_hashed(
        &self,
        hash: u64,
        requested: BorrowedDecodePlanKey<'_>,
    ) -> Option<alloc::sync::Arc<LeopardGf16DecodePlan>> {
        self.cache.lock().get_hashed(hash, requested)
    }

    /// Share a cold build with callers of the same internal, non-recursive builder.
    fn get_or_build(
        &self,
        hash: u64,
        key: DecodePlanKey,
        build: impl FnOnce() -> LeopardGf16DecodePlan,
    ) -> alloc::sync::Arc<LeopardGf16DecodePlan> {
        use alloc::sync::Arc;

        let pending = {
            let mut cache = self.cache.lock();
            if let Some(plan) = cache.get_hashed(hash, borrowed_decode_key(&key)) {
                return plan;
            }
            cache.pending_for(&key)
        };
        let build_and_insert = || {
            // The internal plan builder is non-recursive. Neither computation nor
            // waiting holds the shared cache mutex, so other keys remain available.
            let plan = Arc::new(build());
            self.cache.lock().insert_hashed(hash, key, plan)
        };
        if let Some(pending) = pending {
            // Only callers in this wave own the cell and its result. Oversized
            // results are shared with waiters and released when those calls finish.
            let plan = pending.get_or_init(build_and_insert).clone();
            self.cache.lock().finish_pending(&pending);
            plan
        } else {
            build_and_insert()
        }
    }
}

const INLINE_LOCATOR_ELEMENTS: usize = 256;
const SPARSE_LOCATOR_MAX_TERMS: usize = 16;
// The previous 256-position by 16-term cutoff allowed up to this much work.
const SPARSE_LOCATOR_MAX_LOOKUPS: usize = 4096;

fn use_sparse_locator(work_size: usize, terms: usize) -> bool {
    terms <= SPARSE_LOCATOR_MAX_TERMS
        && work_size.saturating_mul(terms.max(1)) <= SPARSE_LOCATOR_MAX_LOOKUPS
}

// The locator is an XOR convolution of the erasure indicator with the log
// table. The Walsh transform is its own inverse up to a factor of 65,536,
// which is 1 modulo 65,535. For small erasure sets, sum the relevant log-table
// entries directly instead of performing two full transforms.
//
// Only indices below work_size are used by recovery. The table value at zero
// and the transform may represent modular zero as 65,535; normalizing it to 0
// is equivalent for the GF16 scaling operations that consume these values.
// In std this is used only while building a cache-miss plan. Keep it out of
// the cache lookup body to avoid expanding frequently executed dispatch code.
#[cfg_attr(feature = "std", inline(never))]
fn fill_sparse_error_locs16(
    locs: &mut [u16],
    missing_parity: &[usize],
    missing_data: &[usize],
    driver: &LeopardGf16DecodeDriver,
    tables: &LeopardGf16Tables,
) {
    debug_assert_eq!(locs.len(), driver.work_size);
    debug_assert!(
        missing_parity.len() + missing_data.len() + (driver.m - driver.parity_shards)
            <= SPARSE_LOCATOR_MAX_TERMS
    );
    for (i, out) in locs.iter_mut().enumerate() {
        let mut sum = 0u32;
        for &shard_idx in missing_parity {
            sum += u32::from(tables.log_lut[i ^ (shard_idx - driver.data_shards)]);
        }
        for pos in driver.parity_shards..driver.m {
            sum += u32::from(tables.log_lut[i ^ pos]);
        }
        for &shard_idx in missing_data {
            sum += u32::from(tables.log_lut[i ^ (driver.m + shard_idx)]);
        }
        *out = (sum % MODULUS16 as u32) as u16;
    }
}

#[cfg(test)]
fn sparse_error_locs16(
    missing_parity: &[usize],
    missing_data: &[usize],
    driver: &LeopardGf16DecodeDriver,
    tables: &LeopardGf16Tables,
) -> [u16; ORDER16] {
    let mut locs = [0u16; ORDER16];
    fill_sparse_error_locs16(
        &mut locs[..driver.work_size],
        missing_parity,
        missing_data,
        driver,
        tables,
    );
    locs
}

fn build_decode_plan(
    driver: &LeopardGf16DecodeDriver,
    present: &[bool],
    missing_parity: &[usize],
    missing_data: &[usize],
    tables: &LeopardGf16Tables,
) -> LeopardGf16DecodePlan {
    // Cap direct work at 256 * 16 table lookups, including padded parity.
    let terms = missing_parity.len() + missing_data.len() + (driver.m - driver.parity_shards);
    let err_locs = if use_sparse_locator(driver.work_size, terms) {
        let mut locs = SmallVec::<[u16; INLINE_LOCATOR_ELEMENTS]>::new();
        locs.resize(driver.work_size, 0);
        fill_sparse_error_locs16(
            &mut locs[..driver.work_size],
            missing_parity,
            missing_data,
            driver,
            tables,
        );
        #[cfg(feature = "std")]
        {
            // Both zero encodings mean identity. Use the sentinel for
            // present inputs to select direct conversion, and retain zero
            // for missing outputs so inverse scaling selects it as well.
            for (i, &is_present) in present.iter().take(driver.data_shards).enumerate() {
                if is_present && locs[driver.m + i] == 0 {
                    locs[driver.m + i] = MODULUS16 as u16;
                }
            }
            for (i, &is_present) in present
                .iter()
                .skip(driver.data_shards)
                .take(driver.parity_shards)
                .enumerate()
            {
                if is_present && locs[i] == 0 {
                    locs[i] = MODULUS16 as u16;
                }
            }
        }
        locs
    } else if driver.n <= MAX_BOUNDED_LOCATOR_ORDER {
        #[cfg(feature = "std")]
        {
            let mut locs = [0u16; MAX_BOUNDED_LOCATOR_ORDER];
            fill_bounded_error_locs16(&mut locs, missing_parity, missing_data, driver, tables);
            SmallVec::from_slice(&locs[..driver.work_size])
        }
        #[cfg(not(feature = "std"))]
        {
            // Reuse the second half for spectrum scratch.
            let mut locs = SmallVec::from_elem(0, 2 * driver.n);
            fill_bounded_error_locs16(&mut locs, missing_parity, missing_data, driver, tables);
            locs.truncate(driver.work_size);
            locs
        }
    } else {
        #[cfg(feature = "std")]
        {
            let full = compute_error_locs16(missing_parity, missing_data, driver, tables);
            SmallVec::from_slice(&full[..driver.work_size])
        }
        #[cfg(not(feature = "std"))]
        {
            let mut locs = SmallVec::from_elem(0, ORDER16);
            fill_full_error_locs16(
                locs.as_mut_slice().try_into().unwrap(),
                missing_parity,
                missing_data,
                driver,
                tables,
            );
            locs.truncate(driver.work_size);
            locs
        }
    };

    // input_count = m + last-present-data-index + 1 (matches Go's inputCount).
    let mut input_count = driver.m;
    for (i, &p) in present.iter().take(driver.data_shards).enumerate() {
        if p {
            input_count = driver.m + i + 1;
        }
    }

    let ifft_plan = build_ifft_decode_dit16_plan(input_count, driver.n, &tables.fft_skew);
    // At widths up to 32, the forward schedule has at most five blocks.
    let fft_plan = if driver.n >= 64 {
        super::build_fft_dit16_plan::<true>(driver.work_size, driver.n, &tables.fft_skew)
    } else {
        super::build_fft_dit16_plan::<false>(driver.work_size, driver.n, &tables.fft_skew)
    };

    LeopardGf16DecodePlan {
        err_locs,
        input_count,
        ifft_plan,
        fft_plan,
    }
}

#[cfg(feature = "std")]
fn lookup_decode_plan(
    shared: &SharedDecodePlanCache,
    borrowed: BorrowedDecodePlanKey<'_>,
    build: impl FnOnce() -> LeopardGf16DecodePlan,
) -> alloc::sync::Arc<LeopardGf16DecodePlan> {
    use core::hash::BuildHasher;

    // Borrowed and owned keys hash their contents identically. Own the key
    // only on a miss, after hashing outside the mutex.
    let hash = shared.hash_builder.hash_one(borrowed);
    if let Some(plan) = shared.get_hashed(hash, borrowed) {
        return plan;
    }
    shared.get_or_build(hash, own_decode_key(borrowed), build)
}

#[cfg(feature = "std")]
#[inline(never)]
fn lookup_packed_decode_plan<const WORDS: usize>(
    shared: &SharedDecodePlanCache,
    data: usize,
    parity: usize,
    missing_parity: &[usize],
    missing_data: &[usize],
    build: impl FnOnce() -> LeopardGf16DecodePlan,
) -> alloc::sync::Arc<LeopardGf16DecodePlan> {
    let mut bitmap = [0; WORDS];
    let words = &mut bitmap[..(data + parity).div_ceil(BITMAP_WORD_BITS)];
    pack_erasures(words, missing_parity, missing_data);
    lookup_decode_plan(shared, (data, parity, DecodeErasures::Packed(words)), build)
}

/// Memoise plans by shard counts and the complete erasure pattern.
#[cfg(feature = "std")]
fn decode_plan_for(
    driver: &LeopardGf16DecodeDriver,
    present: &[bool],
    missing_parity: &[usize],
    missing_data: &[usize],
    tables: &LeopardGf16Tables,
) -> alloc::sync::Arc<LeopardGf16DecodePlan> {
    use std::sync::OnceLock;

    const MAX_CACHED_PLAN_BYTES: usize = 8 * 1024 * 1024;
    static CACHE: OnceLock<SharedDecodePlanCache> = OnceLock::new();
    let shared = CACHE.get_or_init(|| SharedDecodePlanCache::new(MAX_CACHED_PLAN_BYTES));
    let (data, parity) = (driver.data_shards, driver.parity_shards);
    let build = || build_decode_plan(driver, present, missing_parity, missing_data, tables);
    if present.len() <= INLINE_PRESENCE {
        lookup_decode_plan(
            shared,
            (data, parity, DecodeErasures::Dense(present)),
            build,
        )
    } else if missing_parity.len() + missing_data.len() <= INLINE_ERASURE_INDICES {
        lookup_decode_plan(
            shared,
            (
                data,
                parity,
                DecodeErasures::Sparse(missing_parity, missing_data),
            ),
            build,
        )
    } else if present.len() <= SMALL_BITMAP_WORDS * BITMAP_WORD_BITS {
        lookup_packed_decode_plan::<SMALL_BITMAP_WORDS>(
            shared,
            data,
            parity,
            missing_parity,
            missing_data,
            build,
        )
    } else {
        lookup_packed_decode_plan::<{ ORDER16 / BITMAP_WORD_BITS }>(
            shared,
            data,
            parity,
            missing_parity,
            missing_data,
            build,
        )
    }
}

#[cfg(all(test, feature = "std"))]
#[path = "decode_plan_concurrency_tests.rs"]
mod decode_plan_concurrency_tests;

#[cfg(test)]
pub(crate) fn reconstruct_with_tables16(
    present: &[bool],
    outputs: &mut [&mut [u8]],
    input_data: &[Option<&[u8]>],
    data_shards: usize,
    parity_shards: usize,
    tables: &LeopardGf16Tables,
) -> Result<(), Error> {
    let mut outputs = crate::core::leopard::indexed_test_outputs(present, outputs)?;
    reconstruct_with_tables16_with_options(
        present,
        &mut outputs,
        input_data,
        data_shards,
        parity_shards,
        tables,
        DecodeParallelism::default(),
    )
}

#[allow(clippy::needless_range_loop)]
pub(crate) fn reconstruct_with_tables16_with_options(
    present: &[bool],
    outputs: &mut [DecodeOutput<'_>],
    input_data: &[Option<&[u8]>],
    data_shards: usize,
    parity_shards: usize,
    tables: &LeopardGf16Tables,
    parallelism: DecodeParallelism,
) -> Result<(), Error> {
    let shard_size = super::super::reconstruct::validate_leopard_decode_buffers(
        present,
        outputs,
        input_data,
        data_shards,
        parity_shards,
    )?;
    let total_shards = data_shards + parity_shards;
    if outputs.is_empty() {
        return Ok(());
    }

    // With all data present, a smaller parity transform replaces erasure
    // planning and decoding.
    if data_shards / 2 >= parity_shards && present[..data_shards].iter().all(|&present| present) {
        return parallelism.regenerate_parity(
            &input_data[..data_shards],
            parity_shards,
            outputs,
            2 * WORK_SIZE16,
            0,
            super::super::leopard::leopard_gf16_encode,
        );
    }

    let driver = build_leopard_gf16_decode_driver(data_shards, parity_shards, shard_size)?;
    let shard_u16_len = shard_size / 2;

    let mut missing_parity = SmallVec::<[usize; 32]>::new();
    let mut missing_data = SmallVec::<[usize; 32]>::new();
    for i in data_shards..total_shards {
        if !present[i] {
            missing_parity.push(i);
        }
    }
    for i in 0..data_shards {
        if !present[i] {
            missing_data.push(i);
        }
    }

    let total_missing = missing_parity.len() + missing_data.len();
    if total_missing > parity_shards {
        return Err(Error::TooFewShardsPresent);
    }
    if total_missing == 0 {
        return Ok(());
    }

    // The error locator + FFT/IFFT schedules depend only on the shard counts and
    // erasure pattern (not the data or shard size), so memoise them (std). This
    // is the fixed per-call cost — two full-length FWHTs — that dominates
    // small-shard and repeated same-pattern reconstructs.
    #[cfg(feature = "std")]
    let plan = decode_plan_for(&driver, present, &missing_parity, &missing_data, tables);
    #[cfg(not(feature = "std"))]
    let plan = build_decode_plan(&driver, present, &missing_parity, &missing_data, tables);
    let err_locs = plan.err_locs.as_slice();
    let ifft_plan = &plan.ifft_plan;
    let fft_plan = &plan.fft_plan;

    let chunk_cap = core::cmp::min(shard_u16_len, driver.chunk_size);

    // Work lane and inverse locator for each compact output, in output order.
    let missing: SmallVec<[(usize, u16); 32]> = outputs
        .iter()
        .map(|&(index, _)| {
            let lane = if index >= data_shards {
                index - data_shards
            } else {
                driver.m + index
            };
            (lane, (MODULUS16 as u16).wrapping_sub(err_locs[lane]))
        })
        .collect();

    // Skip forward FFT subtrees that cannot feed any requested missing shard.
    let needed = (driver.shard_size.saturating_mul(total_shards) >= 64 << 10
        && missing.len() <= (parity_shards / 4).max(1))
    .then(|| FftTargets::new(driver.n, missing.iter().map(|&(lane, _)| lane)));

    // GF16 windows can be processed independently at Leopard boundaries.
    // Keep scheduling stable across CPU dispatch choices. Cache admission
    // uses the scratch required by the current backend.
    // Move a quarter of the full chunk to a short second job when the full
    // workspace is oversized and the new second workspace still fits the cache.
    // With 128 lanes, use half chunks when the larger second job exceeds the
    // budget. A third worker can then process one of the three chunks.
    #[cfg(feature = "std")]
    let parallel_chunk_bytes = {
        let full = driver.chunk_size;
        let split = full - full / 4;
        if shard_u16_len > full
            && shard_u16_len <= 2 * split
            && !cacheable_decode_size(driver.n, full, MAY_NEED_CONVERSION_SCRATCH)
        {
            if cacheable_decode_size(driver.n, shard_u16_len - split, MAY_NEED_CONVERSION_SCRATCH) {
                2 * split
            } else if driver.n == 128 {
                full
            } else {
                2 * full
            }
        } else {
            2 * full
        }
    };
    #[cfg(feature = "std")]
    if let Some(result) = parallelism.reconstruct_in_parallel(
        driver.shard_size,
        parallel_chunk_bytes,
        0,
        outputs,
        |start, group_end, group_out| {
            let start = start / 2;
            let group_end = group_end / 2;
            let job_len = group_end - start;
            // A tail-only job does not need a full uncached workspace.
            // Keep the full shape when it can be reused by another job.
            let job_chunk_cap = if job_len < chunk_cap
                && !cacheable_decode_size(driver.n, chunk_cap, MAY_NEED_CONVERSION_SCRATCH)
            {
                job_len
            } else {
                chunk_cap
            };
            with_decode_buffers(driver.n, job_chunk_cap, |buffers| {
                let DecodeBuffers { work, scratch } = buffers;
                let mut offset = start;
                while offset < group_end {
                    let end = (offset + driver.chunk_size).min(group_end);
                    let size = end - offset;
                    compute_reconstruct_chunk(
                        work,
                        scratch,
                        offset,
                        end,
                        size,
                        present,
                        input_data,
                        err_locs,
                        ifft_plan,
                        fft_plan,
                        needed.as_ref(),
                        tables,
                        &driver,
                    )?;
                    for (output, &(work_idx, inv_err)) in group_out.iter_mut().zip(&missing) {
                        super::fused::work_mul_to_user(
                            &work.lane(work_idx)[..size],
                            &mut output[(offset - start) * 2..(end - start) * 2],
                            conversion_scratch(scratch, size),
                            inv_err,
                            tables,
                        );
                    }
                    offset = end;
                }
                Ok(())
            })
        },
    ) {
        return result;
    }

    with_decode_buffers(driver.n, chunk_cap, |buffers| {
        let DecodeBuffers { work, scratch } = buffers;
        let mut offset = 0usize;
        while offset < shard_u16_len {
            let end = core::cmp::min(offset + driver.chunk_size, shard_u16_len);
            let size = end - offset;

            compute_reconstruct_chunk(
                work,
                scratch,
                offset,
                end,
                size,
                present,
                input_data,
                err_locs,
                ifft_plan,
                fft_plan,
                needed.as_ref(),
                tables,
                &driver,
            )?;

            // Step 5: scale each missing shard's transform by the inverse error locator
            // and write it straight into user byte layout at this chunk's byte range.
            for ((_, output), &(work_idx, inv_err)) in outputs.iter_mut().zip(&missing) {
                super::fused::work_mul_to_user(
                    &work.lane(work_idx)[..size],
                    &mut output[offset * 2..end * 2],
                    conversion_scratch(scratch, size),
                    inv_err,
                    tables,
                );
            }
            offset = end;
        }
        Ok(())
    })
}

/// Steps 1-4 of a single reconstruct chunk: multiply the received shards by the
/// error locator, then IFFT -> formal derivative -> FFT. Leaves the recovered
/// transform in `work` for the caller's Step 5 (per-missing-shard scaling +
/// write-out). Shared by the serial and parallel reconstruct paths.
#[allow(clippy::too_many_arguments, clippy::needless_range_loop)]
fn compute_reconstruct_chunk(
    work: &mut FlatWork16,
    #[allow(clippy::ptr_arg)] scratch: &mut Vec<u16>,
    offset: usize,
    end: usize,
    size: usize,
    present: &[bool],
    input_data: &[Option<&[u8]>],
    err_locs: &[u16],
    ifft_plan: &IfftDit16Plan,
    fft_plan: &FftDit16Plan,
    needed: Option<&FftTargets>,
    tables: &LeopardGf16Tables,
    driver: &LeopardGf16DecodeDriver,
) -> Result<(), Error> {
    if MAY_NEED_CONVERSION_SCRATCH && !scratch.is_empty() && scratch.len() < size {
        scratch.resize(size, 0);
    }

    // Step 1: multiply received data by error locator values.
    // Work layout: lanes 0..m = parity, lanes m..m+data_shards = data.
    #[cfg(all(feature = "std", target_arch = "aarch64"))]
    let input_data_shards = ifft_plan.mtrunc - driver.m;
    #[cfg(not(all(feature = "std", target_arch = "aarch64")))]
    let input_data_shards = driver.data_shards;
    for i in 0..input_data_shards {
        let work_idx = driver.m + i;
        if present[i] {
            let input = input_data[i].ok_or(Error::TooFewShardsPresent)?;
            super::fused::user_to_work_mul(
                &input[offset * 2..end * 2],
                &mut work.lane_mut(work_idx)[..size],
                conversion_scratch(scratch, size),
                err_locs[work_idx],
                tables,
            );
        } else {
            work.lane_mut(work_idx)[..size].fill(0);
        }
    }
    for i in 0..driver.parity_shards {
        let shard_idx = driver.data_shards + i;
        if present[shard_idx] {
            let input = input_data[shard_idx].ok_or(Error::TooFewShardsPresent)?;
            super::fused::user_to_work_mul(
                &input[offset * 2..end * 2],
                &mut work.lane_mut(i)[..size],
                conversion_scratch(scratch, size),
                err_locs[i],
                tables,
            );
        } else {
            work.lane_mut(i)[..size].fill(0);
        }
    }
    #[cfg(all(feature = "std", target_arch = "aarch64"))]
    work.clear_lanes(driver.parity_shards..driver.m, size);
    #[cfg(not(all(feature = "std", target_arch = "aarch64")))]
    {
        for i in driver.parity_shards..driver.m {
            work.lane_mut(i)[..size].fill(0);
        }
        for i in driver.work_size..driver.n {
            work.lane_mut(i)[..size].fill(0);
        }
    }

    // Step 2: IFFT.
    ifft_dit_decode16_with_plan(work, size, ifft_plan, tables, driver.n);
    // Step 3: formal derivative.
    compute_formal_derivative16(work, driver.n, size);
    // Step 4: FFT.
    fft_dit_decode16_with_plan(work, size, fft_plan, tables, driver, needed);

    Ok(())
}

pub(super) fn ifft_dit_decode16_with_plan(
    work: &mut FlatWork16,
    size: usize,
    plan: &IfftDit16Plan,
    tables: &LeopardGf16Tables,
    n: usize,
) {
    // The suffix starts before all omitted data and transform padding. Clear
    // it before the first butterfly reads the possibly partial radix-4 group.
    #[cfg(all(feature = "std", target_arch = "aarch64"))]
    work.clear_lanes(plan.mtrunc..plan.m, size);
    let (initial_blocks, later_blocks) = plan.stage4_slices();
    if initial_blocks.is_empty() {
        #[cfg(not(all(feature = "std", target_arch = "aarch64")))]
        for idx in plan.mtrunc..plan.m {
            work.lane_mut(idx)[..size].fill(0);
        }
    } else {
        for block in initial_blocks {
            #[cfg(not(all(feature = "std", target_arch = "aarch64")))]
            {
                let available = core::cmp::min(plan.mtrunc.saturating_sub(block.r()), 4);
                for slot_idx in (block.r() + available)..(block.r() + 4) {
                    if slot_idx < n {
                        work.lane_mut(slot_idx)[..size].fill(0);
                    }
                }
            }
            dit4_decode_at_16::<false>(work, size, block, tables);
        }

        #[cfg(not(all(feature = "std", target_arch = "aarch64")))]
        {
            for idx in plan.clear_start..plan.m {
                if idx < n {
                    work.lane_mut(idx)[..size].fill(0);
                }
            }
        }
        for block in later_blocks {
            dit4_decode_at_16::<false>(work, size, block, tables);
        }
    }

    if let Some(stage) = plan.final_stage {
        for i in 0..stage.dist {
            let a = i;
            let b = i + stage.dist;
            if b < n
                && let Some((ra, rb)) = get_pair_mut_flat16(work, a, b, size)
            {
                ifft_dit2_16(ra, rb, stage.log_m, tables);
            }
        }
    }
}

enum FftTargets {
    Single(usize),
    // Only internal nodes are tested. A set leaf is represented by marking
    // its parent and ancestors, so n bits suffice for n output lanes.
    Packed(SmallVec<[u64; 16]>),
}

impl FftTargets {
    const WORD_BITS: usize = u64::BITS as usize;

    fn new(n: usize, mut lanes: impl ExactSizeIterator<Item = usize>) -> Self {
        if lanes.len() == 1 {
            return Self::Single(lanes.next().expect("one requested FFT output"));
        }
        let mut nodes = SmallVec::from_elem(0u64, n.div_ceil(Self::WORD_BITS));
        for lane in lanes {
            let mut node = (n + lane) / 2;
            while node != 0 {
                let word = &mut nodes[node / Self::WORD_BITS];
                let bit = 1 << (node % Self::WORD_BITS);
                if *word & bit != 0 {
                    break;
                }
                *word |= bit;
                node /= 2;
            }
        }
        Self::Packed(nodes)
    }

    #[inline]
    fn needs(&self, n: usize, start: usize, width: usize) -> bool {
        match self {
            // Each block starts on a multiple of its power-of-two width.
            // The XOR stays below width exactly when both lanes share it.
            Self::Single(lane) => (lane ^ start) < width,
            Self::Packed(nodes) => {
                let node = (n + start) / width;
                nodes[node / Self::WORD_BITS] & (1 << (node % Self::WORD_BITS)) != 0
            }
        }
    }
}

#[cfg(test)]
#[test]
fn fft_targets_match_subtree_ranges() {
    for n in [2usize, 8, 64, 128, 1024, 2048, ORDER16] {
        for lanes in [
            &[][..],
            &[0],
            &[n - 1],
            &[0, (n - 1).min(63), (n - 1).min(64), n - 1],
        ] {
            let targets = FftTargets::new(n, lanes.iter().copied());
            for shift in 1..=n.trailing_zeros() {
                let width = 1 << shift;
                for start in (0..n).step_by(width) {
                    let wanted = lanes
                        .iter()
                        .any(|&lane| (start..start + width).contains(&lane));
                    assert_eq!(
                        targets.needs(n, start, width),
                        wanted,
                        "n={n}, width={width}, start={start}, lanes={lanes:?}"
                    );
                }
            }
            match targets {
                FftTargets::Single(_) => assert_eq!(lanes.len(), 1),
                FftTargets::Packed(nodes) => {
                    assert_ne!(lanes.len(), 1);
                    assert_eq!(nodes.len(), n.div_ceil(FftTargets::WORD_BITS));
                    assert_eq!(nodes.spilled(), n > 1024);
                }
            }
        }
    }
}

fn for_each_marked_fft_node(
    words: &[u64],
    range: core::ops::Range<usize>,
    mut visit: impl FnMut(usize),
) {
    if range.is_empty() {
        return;
    }
    let width = FftTargets::WORD_BITS;
    let first_word = range.start / width;
    let last_word = (range.end - 1) / width;
    let mut offset = first_word * width;
    for &word in &words[first_word..=last_word] {
        // The first and last words may also contain nodes from other stages.
        let low = range.start.saturating_sub(offset);
        let high = (range.end - offset).min(width);
        let mut bits = word & (u64::MAX << low) & (u64::MAX >> (width - high));
        while bits != 0 {
            visit(offset + bits.trailing_zeros() as usize);
            bits &= bits - 1;
        }
        offset += width;
    }
}

#[cfg(test)]
#[test]
fn fft_marked_node_ranges_clip_word_boundaries() {
    let words = [0x8000_0000_0000_0003, u64::MAX, 0x8000_0000_0000_0081];
    for range in [
        0..0,
        1..2,
        4..137,
        63..129,
        64..128,
        127..130,
        128..192,
        0..192,
    ] {
        let expected: Vec<_> = range
            .clone()
            .filter(|&node| words[node / 64] & (1 << (node % 64)) != 0)
            .collect();
        let mut actual = Vec::new();
        for_each_marked_fft_node(&words, range, |node| actual.push(node));
        assert_eq!(actual, expected);
    }
}

fn fft_dit_decode16_with_plan(
    work: &mut FlatWork16,
    size: usize,
    plan: &FftDit16Plan,
    tables: &LeopardGf16Tables,
    driver: &LeopardGf16DecodeDriver,
    needed: Option<&FftTargets>,
) {
    let n = driver.n;
    match (n >= 64, needed) {
        (true, Some(FftTargets::Single(lane))) => {
            let mut shift = n.trailing_zeros();
            let mut first = 0;
            let last_lane = driver.work_size - 1;
            while shift >= 2 {
                // Each stage stores its blocks consecutively in lane order.
                // The target belongs to one block at each power-of-two span.
                let block = &plan.stage4_blocks[first + (lane >> shift)];
                dit4_decode_at_16::<true>(work, size, block, tables);
                first += (last_lane >> shift) + 1;
                shift -= 2;
            }
        }
        (true, Some(FftTargets::Packed(words))) => {
            let mut shift = n.trailing_zeros();
            let mut first = 0;
            let last_lane = driver.work_size - 1;
            while shift >= 2 {
                let first_node = n >> shift;
                let blocks = (last_lane >> shift) + 1;
                for_each_marked_fft_node(words, first_node..first_node + blocks, |node| {
                    let block = &plan.stage4_blocks[first + (node - first_node)];
                    dit4_decode_at_16::<true>(work, size, block, tables);
                });
                first += blocks;
                shift -= 2;
            }
        }
        _ => {
            for block in &plan.stage4_blocks {
                // A radix-4 block feeds exactly the leaves in this contiguous subtree.
                let width = 4 * block.dist();
                if needed.is_some_and(|needed| !needed.needs(n, block.r(), width)) {
                    continue;
                }
                dit4_decode_at_16::<true>(work, size, block, tables);
            }
        }
    }

    let (pairs, needed) = match needed {
        // The last stage only mixes adjacent lanes, so a single requested
        // lane needs exactly one pair.
        Some(FftTargets::Single(lane)) => {
            let pair = lane / 2;
            (pair..(pair + 1).min(plan.final_pairs), None)
        }
        _ => (0..plan.final_pairs, needed),
    };
    if pairs.is_empty() {
        return;
    }
    let first_lane = 2 * pairs.start;
    let stride = work.lane_len();
    let lanes = work.lanes_mut(first_lane..2 * pairs.end);
    if let (true, Some(FftTargets::Packed(words))) = (n >= 64, needed) {
        // At the final stage each bitmap node corresponds to two adjacent lanes.
        let first_node = (n + first_lane) / 2;
        let span = 2 * stride;
        for_each_marked_fft_node(words, first_node..first_node + pairs.len(), |node| {
            let pair = node - first_node;
            let offset = pair * span;
            let (a, b) = lanes[offset..offset + span].split_at_mut(stride);
            let log_m = tables.fft_skew[first_lane + 2 * pair];
            fft_dit2_16(&mut a[..size], &mut b[..size], log_m, tables);
        });
        return;
    }
    let skew = tables.fft_skew[first_lane..].iter().step_by(2);
    for (i, (lanes, &log_m)) in lanes.chunks_exact_mut(2 * stride).zip(skew).enumerate() {
        if needed.is_some_and(|needed| !needed.needs(n, first_lane + i * 2, 2)) {
            continue;
        }
        let (a, b) = lanes.split_at_mut(stride);
        fft_dit2_16(&mut a[..size], &mut b[..size], log_m, tables);
    }
}

fn compute_formal_derivative16(work: &mut FlatWork16, n: usize, size: usize) {
    #[cfg(target_arch = "aarch64")]
    if size == work.lane(0).len() {
        // With power-of-two n, both groups fit around every split. Keep the
        // original split order so each group sees earlier XORs as before.
        for mid in 1..n {
            let width = mid & !(mid - 1);
            let (lo, hi) = work.adjacent_lane_groups(mid, width);
            slice_xor_u16(lo, hi);
        }
        return;
    }
    for i in 1..n {
        let width = ((i ^ (i - 1)) + 1) >> 1;
        for j in 0..width {
            let lo_idx = i - width + j;
            let hi_idx = i + j;
            if hi_idx < n && lo_idx < n {
                // Go: slicesXor(work[i-width:i], work[i:i+width]) modifies v1=work[i-width:i]
                // slicesXor(v1, v2) → for each j: sliceXor(v2[j], v1[j]) → v1[j] ^= v2[j]
                // So: work[lo_idx] ^= work[hi_idx], i.e., lo ^= hi
                if let Some((lo, hi)) = get_pair_mut_flat16(work, lo_idx, hi_idx, size) {
                    slice_xor_u16(lo, hi);
                }
            }
        }
    }
}

fn get_pair_mut_flat16(
    work: &mut FlatWork16,
    i: usize,
    j: usize,
    size: usize,
) -> Option<(&mut [u16], &mut [u16])> {
    if i == j || i >= work.lanes() || j >= work.lanes() {
        return None;
    }
    // SAFETY: i != j and both < lanes (checked above); lane_mut(i) and lane_mut(j) return slices over disjoint lanes, so the two &mut [u16] from the raw-pointer reborrow never alias.
    unsafe {
        let ptr = work as *mut FlatWork16;
        let lane_i = (*ptr).lane_mut(i);
        let lane_j = (*ptr).lane_mut(j);
        Some((&mut lane_i[..size], &mut lane_j[..size]))
    }
}

fn dit4_decode_at_16<const FORWARD: bool>(
    work: &mut FlatWork16,
    size: usize,
    block: &Stage4Block,
    tables: &LeopardGf16Tables,
) {
    let stride = work.lane_len();
    assert!(size <= stride);
    let group_len = block.dist() * stride;
    // Decode plans include every lane of each butterfly, including initialized padding.
    let lanes = work.lanes_mut(block.r()..block.r() + 4 * block.dist());
    let base = lanes.as_mut_ptr();
    #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
    let fuse_radix4 = size >= super::mul_simd::MIN_RADIX4_NEON_LANE_LEN && size.is_multiple_of(16);
    for i in 0..block.dist() {
        // SAFETY: The checked block contains four groups of dist lanes. Each
        // slice starts within a different group, and size fits within a lane.
        let (a, b, c, d) = unsafe {
            let lane = base.add(i * stride);
            (
                core::slice::from_raw_parts_mut(lane, size),
                core::slice::from_raw_parts_mut(lane.add(group_len), size),
                core::slice::from_raw_parts_mut(lane.add(group_len * 2), size),
                core::slice::from_raw_parts_mut(lane.add(group_len * 3), size),
            )
        };
        if FORWARD {
            #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
            if fuse_radix4
                && super::mul_simd::try_radix4_neon::<false>(
                    [a, b, c, d],
                    [block.log_m01, block.log_m23, block.log_m02],
                    tables,
                )
            {
                continue;
            }
            fft_dit4_16(
                a,
                b,
                c,
                d,
                block.log_m01,
                block.log_m23,
                block.log_m02,
                tables,
            );
        } else {
            #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
            if fuse_radix4
                && super::mul_simd::try_radix4_neon::<true>(
                    [a, b, c, d],
                    [block.log_m01, block.log_m23, block.log_m02],
                    tables,
                )
            {
                continue;
            }
            ifft_dit4_16(
                a,
                b,
                c,
                d,
                block.log_m01,
                block.log_m23,
                block.log_m02,
                tables,
            );
        }
    }
}

#[cfg(test)]
mod decode_driver_boundary_tests {
    #[cfg(all(feature = "std", target_arch = "aarch64"))]
    #[test]
    fn ifft_clears_reused_suffix_for_full_and_partial_lanes() {
        use super::{FlatWork16, build_ifft_decode_dit16_plan, ifft_dit_decode16_with_plan};

        let tables = super::init_leopard_gf16_tables();
        for n in [2, 4, 16, 32, 128] {
            for input_count in [1, n / 2, n / 2 + 1, n - 1, n] {
                let plan = build_ifft_decode_dit16_plan(input_count, n, &tables.fft_skew);
                for size in [32, 64] {
                    let mut reused = FlatWork16::new(n, 64);
                    let mut clean = FlatWork16::new(n, 64);
                    for i in 0..n {
                        reused.lane_mut(i).fill(0x4e91 ^ (i as u16 * 31));
                        clean.lane_mut(i).copy_from_slice(reused.lane(i));
                        if i >= input_count {
                            clean.lane_mut(i)[..size].fill(0);
                        }
                    }
                    ifft_dit_decode16_with_plan(&mut reused, size, &plan, tables, n);
                    ifft_dit_decode16_with_plan(&mut clean, size, &plan, tables, n);
                    for i in 0..n {
                        assert_eq!(reused.lane(i), clean.lane(i));
                        assert!(
                            reused.lane(i)[size..]
                                .iter()
                                .all(|&v| v == 0x4e91 ^ (i as u16 * 31))
                        );
                    }
                }
            }
        }
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn grouped_derivative_matches_ordered_lane_xor() {
        use super::{FlatWork16, Vec, alloc::vec};

        for n in [2usize, 4, 16, 128] {
            let lane_len = 96;
            for size in [32, 64, lane_len] {
                let mut work = FlatWork16::new(n, lane_len);
                let mut reference = vec![vec![0u16; lane_len]; n];
                for (i, lane) in reference.iter_mut().enumerate() {
                    for (j, value) in lane.iter_mut().enumerate() {
                        *value = ((i * 0x9e37) ^ (j * 0xc2b3) ^ (i * j * 127)) as u16;
                    }
                    work.lane_mut(i).copy_from_slice(lane);
                }
                for mid in 1..n {
                    let width = 1 << mid.trailing_zeros();
                    let (before, after) = reference.split_at_mut(mid);
                    for (lo, hi) in before[mid - width..].iter_mut().zip(after) {
                        for j in 0..size {
                            lo[j] ^= hi[j];
                        }
                    }
                }
                super::compute_formal_derivative16(&mut work, n, size);
                assert_eq!((0..n).map(|i| work.lane(i)).collect::<Vec<_>>(), reference);
            }
        }
    }

    #[cfg(any(
        not(feature = "std"),
        all(target_arch = "aarch64", target_endian = "little")
    ))]
    #[test]
    fn fused_decode_workspace_has_no_conversion_scratch() {
        let buffers = super::DecodeBuffers::new(16, 32 * 1024);
        assert_eq!(buffers.scratch.capacity(), 0);
    }

    #[cfg(all(
        target_arch = "aarch64",
        any(not(feature = "std"), target_endian = "little")
    ))]
    #[test]
    fn locator_reduction_matches_division_for_all_inputs_at_edge_factors() {
        for factor in [0u16, 1, 2, 3, 255, 256, 257, 32767, 32768, 65534, 65535] {
            for value in 0..=u16::MAX {
                let expected = ((u64::from(value) * u64::from(factor)) % 65535) as u16;
                assert_eq!(super::mul_locator_mod16(value, factor), expected);
            }
        }
    }

    #[test]
    fn error_locator_matches_wide_product_reference() {
        use super::{MODULUS16, ORDER16};
        let tables = super::init_leopard_gf16_tables();
        for (data_count, parity_count, missing_data, missing_parity) in [
            (10, 4, &[0, 3][..], &[10][..]),
            (16, 8, &[1, 15][..], &[19, 23][..]),
            (100, 27, &[0, 49, 99][..], &[100, 126][..]),
            (8190, 4, &[0, 4095, 8189][..], &[8193][..]),
            (16382, 4, &[2, 8191, 16381][..], &[16384][..]),
            (65532, 4, &[0, 32767, 65531][..], &[65535][..]),
        ] {
            let driver =
                super::build_leopard_gf16_decode_driver(data_count, parity_count, 64).unwrap();
            let actual = super::compute_error_locs16(missing_parity, missing_data, &driver, tables);
            let mut expected = super::alloc::vec![0u16; ORDER16];
            for &i in missing_parity {
                expected[i - data_count] = 1;
            }
            for value in &mut expected[parity_count..driver.m] {
                *value = 1;
            }
            for &i in missing_data {
                expected[driver.m + i] = 1;
            }
            super::fwht16_mtrunc(&mut expected, ORDER16, driver.work_size);
            for (value, &factor) in expected.iter_mut().zip(tables.log_walsh.iter()) {
                *value = ((u64::from(*value) * u64::from(factor)) % MODULUS16 as u64) as u16;
            }
            super::fwht16_variable(&mut expected);
            assert_eq!(
                actual.as_slice(),
                expected.as_slice(),
                "data={data_count}, parity={parity_count}"
            );
        }
    }

    #[test]
    fn permits_the_full_field_transform_order() {
        let driver =
            super::build_leopard_gf16_decode_driver(super::super::ORDER16 - 4, 4, 64).unwrap();
        assert_eq!(driver.n, super::super::ORDER16);
        assert_eq!(
            super::build_leopard_gf16_decode_driver(super::super::ORDER16 - 3, 4, 64),
            Err(crate::Error::TooManyShards),
        );
    }
}

#[cfg(all(test, feature = "std"))]
mod decode_buffer_tests {
    use super::*;

    #[test]
    fn decode_workspace_retention_preserves_small_buffers_across_oversized_calls() {
        let needs_scratch = needs_conversion_scratch();
        assert!(!cacheable_decode_size(
            usize::MAX,
            usize::MAX,
            needs_scratch
        ));
        assert!(!cacheable_decode_size(65, 32 * 1024, needs_scratch));
        let small_bytes = (16 + usize::from(needs_scratch)) * 64 * 2;
        DECODE_BUFFER_CACHE.with(|cache| *cache.borrow_mut() = None);
        with_decode_buffers(16, 64, |buffers| {
            assert_eq!(buffers.retained_bytes(), small_bytes);
        });
        let warmed = DECODE_BUFFER_CACHE
            .with(|cache| cache.borrow().as_ref().unwrap().work.lane(0).as_ptr());
        with_decode_buffers(65, 32 * 1024, |buffers| {
            assert!(buffers.retained_bytes() > MAX_CACHED_DECODE_BYTES);
        });
        DECODE_BUFFER_CACHE.with(|cache| {
            let cache = cache.borrow();
            let buffers = cache.as_ref().unwrap();
            assert_eq!(buffers.work.lane(0).as_ptr(), warmed);
            assert_eq!(buffers.retained_bytes(), small_bytes);
        });
        with_decode_buffers(16, 64, |buffers| {
            assert_eq!(buffers.work.lane(0).as_ptr(), warmed);
        });
    }

    #[test]
    fn decode_workspace_repacks_nearby_layouts_in_both_directions() {
        DECODE_BUFFER_CACHE.with(|cache| *cache.borrow_mut() = None);
        let initial = with_decode_buffers(64, 16 * 1024, |buffers| buffers.work.lane(0).as_ptr());
        for (lanes, len) in [(64, 12 * 1024), (128, 8 * 1024), (64, 16 * 1024)] {
            with_decode_buffers(lanes, len, |buffers| {
                assert_eq!(buffers.work.lanes(), lanes);
                let first = buffers.work.lane(0);
                let second = buffers.work.lane(1);
                assert_eq!(first.as_ptr(), initial);
                assert_eq!(first.len(), len);
                assert_eq!(second.as_ptr(), initial.wrapping_add(len));
                assert_eq!(buffers.work.allocated_bytes(), 2 * 1024 * 1024);
            });
        }
        with_decode_buffers(64, 8 * 1024, |buffers| {
            assert_eq!(buffers.work.allocated_bytes(), 1024 * 1024);
        });
    }

    #[test]
    fn decode_retention_rechecks_actual_scratch_capacity() {
        DECODE_BUFFER_CACHE.with(|cache| *cache.borrow_mut() = None);
        // Equality is permitted, but any capacity growth must release the pair.
        let needs_scratch = needs_conversion_scratch();
        let lanes = 32 - usize::from(needs_scratch);
        assert!(cacheable_decode_size(lanes, 64 * 1024, needs_scratch));
        with_decode_buffers(lanes, 64 * 1024, |buffers| {
            assert_eq!(buffers.retained_bytes(), MAX_CACHED_DECODE_BYTES);
        });
        DECODE_BUFFER_CACHE.with(|cache| assert!(cache.borrow().is_some()));
        with_decode_buffers(lanes, 64 * 1024, |buffers| {
            buffers.scratch.reserve_exact(1);
            assert!(buffers.retained_bytes() > MAX_CACHED_DECODE_BYTES);
        });
        DECODE_BUFFER_CACHE.with(|cache| assert!(cache.borrow().is_none()));
    }
}

#[cfg(all(test, feature = "std"))]
mod decode_plan_budget_tests {
    use super::*;
    use alloc::sync::Arc;
    use core::hash::BuildHasher;

    fn plan(data: usize, missing: usize) -> (DecodePlanKey, Arc<LeopardGf16DecodePlan>) {
        let driver = build_leopard_gf16_decode_driver(data, 4, 64).unwrap();
        let mut present = SmallVec::from_elem(true, data + 4);
        present[missing] = false;
        let plan = build_decode_plan(
            &driver,
            &present,
            &[],
            &[missing],
            init_leopard_gf16_tables(),
        );
        let erasures = if present.len() <= INLINE_PRESENCE {
            DecodeErasures::Dense(present)
        } else {
            let mut words = vec![0; present.len().div_ceil(BITMAP_WORD_BITS)];
            pack_erasures(&mut words, &[], &[missing]);
            DecodeErasures::Packed(words.into_boxed_slice())
        };
        ((data, 4, erasures), Arc::new(plan))
    }

    fn insert(
        cache: &SharedDecodePlanCache,
        key: DecodePlanKey,
        plan: Arc<LeopardGf16DecodePlan>,
    ) -> Arc<LeopardGf16DecodePlan> {
        let hash = cache.hash_builder.hash_one(&key);
        cache.cache.lock().insert_hashed(hash, key, plan)
    }

    fn get(
        cache: &SharedDecodePlanCache,
        key: &DecodePlanKey,
    ) -> Option<Arc<LeopardGf16DecodePlan>> {
        cache.get_hashed(cache.hash_builder.hash_one(key), borrowed_decode_key(key))
    }

    #[test]
    fn plan_budget_evicts_lru_and_charges_duplicate_inserts_once() {
        let (first_key, first) = plan(10, 0);
        let (second_key, second) = plan(10, 1);
        let (third_key, third) = plan(10, 2);
        let entry_bytes = first.retained_bytes() + core::mem::size_of::<DecodePlanKey>();
        assert_eq!(first.retained_bytes(), second.retained_bytes());
        assert_eq!(first.retained_bytes(), third.retained_bytes());
        let cache = SharedDecodePlanCache::new(entry_bytes * 2);
        insert(&cache, first_key.clone(), first.clone());
        insert(&cache, second_key.clone(), second);
        assert!(Arc::ptr_eq(&get(&cache, &first_key).unwrap(), &first));
        insert(&cache, third_key.clone(), third);
        assert!(get(&cache, &second_key).is_none());
        let (_, duplicate) = plan(10, 0);
        assert!(Arc::ptr_eq(
            &insert(&cache, first_key.clone(), duplicate),
            &first
        ));
        {
            let state = cache.cache.lock();
            assert_eq!(state.retained_bytes, entry_bytes * 2);
            assert_eq!(state.entries.len(), 2);
        }
        assert!(get(&cache, &third_key).is_some());
    }

    #[test]
    fn oversized_plan_preserves_hot_entries_and_spilled_keys_are_charged() {
        let (small_key, small) = plan(10, 0);
        let small_bytes = small.retained_bytes() + core::mem::size_of::<DecodePlanKey>();
        let cache = SharedDecodePlanCache::new(small_bytes);
        insert(&cache, small_key.clone(), small.clone());
        let (large_key, large) = plan(300, 0);
        assert!(matches!(&large_key.2, DecodeErasures::Packed(words) if words.len() == 5));
        assert!(large.retained_bytes() > small_bytes);
        assert!(Arc::ptr_eq(
            &insert(&cache, large_key.clone(), large.clone()),
            &large
        ));
        assert!(get(&cache, &large_key).is_none());
        assert!(Arc::ptr_eq(&get(&cache, &small_key).unwrap(), &small));
        assert_eq!(cache.cache.lock().retained_bytes, small_bytes);

        let exact_key = large_key.clone();
        let large_bytes = large.retained_bytes() + decode_key_bytes(&exact_key);
        let exact = SharedDecodePlanCache::new(large_bytes);
        insert(&exact, exact_key, large.clone());
        assert_eq!(exact.cache.lock().retained_bytes, large_bytes);
        let short = SharedDecodePlanCache::new(large_bytes - 1);
        insert(&short, large_key.clone(), large);
        assert_eq!(short.cache.lock().retained_bytes, 0);
    }
}

#[cfg(test)]
mod sparse_locator_tests {
    use super::*;
    use crate::{CodecFamily, CodecOptions, galois_8::ReedSolomon};
    use alloc::{vec, vec::Vec};

    #[test]
    fn sparse_locator_matches_full_transform_for_varied_erasures() {
        let tables = init_leopard_gf16_tables();
        for (data, parity) in [
            (1usize, 1usize),
            (4, 2),
            (10, 4),
            (16, 8),
            (20, 3),
            (63, 5),
            (150, 3),
            (250, 3),
        ] {
            let driver = build_leopard_gf16_decode_driver(data, parity, 64).unwrap();
            for seed in 0..12usize {
                let missing = 1 + seed % parity.min(4);
                let mut positions: Vec<usize> = (0..data + parity).collect();
                for j in 0..missing {
                    let pick =
                        j + (seed.wrapping_mul(7919).wrapping_add(j * 101)) % (positions.len() - j);
                    positions.swap(j, pick);
                }
                let mut missing_data = vec![];
                let mut missing_parity = vec![];
                for &idx in &positions[..missing] {
                    if idx < data {
                        missing_data.push(idx);
                    } else {
                        missing_parity.push(idx);
                    }
                }
                let got = sparse_error_locs16(&missing_parity, &missing_data, &driver, tables);
                let expected =
                    compute_error_locs16(&missing_parity, &missing_data, &driver, tables);
                for (i, (&actual, &reference)) in got[..driver.work_size]
                    .iter()
                    .zip(&expected[..driver.work_size])
                    .enumerate()
                {
                    assert_eq!(
                        u32::from(actual) % MODULUS16 as u32,
                        u32::from(reference) % MODULUS16 as u32,
                        "data={data}, parity={parity}, seed={seed}, i={i}"
                    );
                }
            }
        }
    }

    #[test]
    fn plan_selector_preserves_values_at_thresholds() {
        let tables = init_leopard_gf16_tables();
        for (data, parity, data_lost, parity_lost, sparse) in [
            (224usize, 17usize, 1usize, 0usize, true), // 256 * 16
            (224, 17, 2, 0, false),                    // 17 terms
            (225, 17, 1, 0, false),                    // 257 * 16
            (32, 16, 16, 0, true),
            (248, 8, 8, 0, true),
            (252, 4, 1, 0, true),   // 256 inline sparse locators
            (253, 4, 1, 0, true),   // 257 sparse locators use the heap
            (96, 32, 17, 0, false), // 128 points and 128 scratch values fit inline
            (97, 32, 17, 0, false), // 256 points and scratch use the heap
            (508, 4, 1, 1, true),   // wide and mixed
            (2044, 3, 1, 0, true),  // 2048 * 2, including padding
            (2045, 3, 1, 0, false),
            (4092, 4, 1, 0, true),  // 4096 * 1
            (4093, 4, 1, 1, false), // 8,192-point transform with radix-2 tail
            (8190, 4, 2, 1, false), // full-field fallback
        ] {
            let driver = build_leopard_gf16_decode_driver(data, parity, 64).unwrap();
            let terms = data_lost + parity_lost + driver.m - parity;
            assert_eq!(use_sparse_locator(driver.work_size, terms), sparse);
            let missing_data: Vec<_> = (0..data_lost).map(|i| i * 3 % data).collect();
            let missing_parity: Vec<_> = (data..data + parity_lost).collect();
            let mut present = vec![true; data + parity];
            for &i in missing_data.iter().chain(&missing_parity) {
                present[i] = false;
            }
            let plan = build_decode_plan(&driver, &present, &missing_parity, &missing_data, tables);
            let expected = compute_error_locs16(&missing_parity, &missing_data, &driver, tables);
            for (i, (&actual, &reference)) in plan.err_locs[..driver.work_size]
                .iter()
                .zip(&expected[..driver.work_size])
                .enumerate()
            {
                assert_eq!(
                    u32::from(actual) % MODULUS16 as u32,
                    u32::from(reference) % MODULUS16 as u32,
                    "data={data}, parity={parity}, terms={terms}, i={i}"
                );
            }
            assert_eq!(plan.err_locs.len(), driver.work_size);
            #[cfg(feature = "std")]
            let storage_len = driver.work_size;
            #[cfg(not(feature = "std"))]
            let storage_len = if sparse {
                driver.work_size
            } else if driver.n <= MAX_BOUNDED_LOCATOR_ORDER {
                2 * driver.n
            } else {
                ORDER16
            };
            assert_eq!(
                plan.err_locs.spilled(),
                storage_len > INLINE_LOCATOR_ELEMENTS
            );
            if !sparse && driver.n > MAX_BOUNDED_LOCATOR_ORDER {
                assert_eq!(plan.err_locs.as_slice(), &expected[..driver.work_size]);
            }
        }
    }

    #[test]
    fn canonical_zero_preserves_recovered_parity() {
        let tables = init_leopard_gf16_tables();
        let driver = build_leopard_gf16_decode_driver(224, 32, 64).unwrap();
        let codec = ReedSolomon::with_options(
            224,
            32,
            CodecOptions::builder()
                .codec_family(CodecFamily::LeopardGF16)
                .max_parallel_jobs(1)
                .build(),
        )
        .unwrap();
        let mut shards: Vec<Vec<u8>> = (0..256)
            .map(|i| (0..64).map(|j| (i * 31 + j * 17 + j / 11) as u8).collect())
            .collect();
        codec.encode(&mut shards).unwrap();
        // Index zero is respectively missing and present in these cases, so
        // output inverse scaling and present-input scaling both exercise the
        // alternative representation of zero.
        for missing_parity in [[224usize, 225], [226, 227]] {
            let full = compute_error_locs16(&missing_parity, &[], &driver, tables);
            let sparse = sparse_error_locs16(&missing_parity, &[], &driver, tables);
            assert_eq!(full[0], MODULUS16 as u16);
            assert_eq!(sparse[0], 0);
            #[cfg(feature = "std")]
            {
                let mut present = vec![true; 256];
                for &idx in &missing_parity {
                    present[idx] = false;
                }
                let plan = build_decode_plan(&driver, &present, &missing_parity, &[], tables);
                let expected = if present[224] { MODULUS16 as u16 } else { 0 };
                assert_eq!(plan.err_locs[0], expected);
            }
            let mut missing: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
            for idx in missing_parity {
                missing[idx] = None;
            }
            codec.reconstruct(&mut missing).unwrap();
            assert_eq!(
                missing,
                shards.iter().cloned().map(Some).collect::<Vec<_>>()
            );
        }
    }
}

#[cfg(all(test, feature = "std"))]
mod sparse_plan_concurrency_tests {
    use crate::{CodecFamily, CodecOptions, ShardSlot, galois_8::ReedSolomon};
    use std::sync::{Arc, Barrier};

    #[test]
    fn parallel_chunks_recover_exact_bytes_with_reused_sparse_plan() {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap();
        pool.install(|| {
            let codec = ReedSolomon::with_options(
                10,
                4,
                CodecOptions::builder()
                    .codec_family(CodecFamily::LeopardGF16)
                    .max_parallel_jobs(4)
                    .build(),
            )
            .unwrap();
            let size = 65536 + 64;
            let mut source: Vec<Vec<u8>> = (0..14)
                .map(|i| {
                    (0..size)
                        .map(|j| (i * 31 + j * 17 + j / 11) as u8)
                        .collect()
                })
                .collect();
            codec.encode(&mut source).unwrap();
            let mut slots: Vec<_> = source.iter().cloned().map(ShardSlot::new_present).collect();
            for _ in 0..2 {
                for slot in &mut slots[..4] {
                    slot.mark_missing();
                }
                codec.reconstruct(&mut slots).unwrap();
                assert!(
                    slots
                        .iter()
                        .zip(&source)
                        .all(|(slot, expected)| slot.is_present() && slot.as_inner() == expected)
                );
            }
        });
    }

    #[test]
    fn concurrent_cached_and_distinct_patterns_recover_exact_bytes() {
        let codec = Arc::new(
            ReedSolomon::with_options(
                10,
                4,
                CodecOptions::builder()
                    .codec_family(CodecFamily::LeopardGF16)
                    .max_parallel_jobs(1)
                    .build(),
            )
            .unwrap(),
        );
        let mut source: Vec<Vec<u8>> = (0..14)
            .map(|i| (0..64).map(|j| (i * 31 + j * 17 + j / 11) as u8).collect())
            .collect();
        codec.encode(&mut source).unwrap();
        let source = Arc::new(source);
        let barrier = Arc::new(Barrier::new(24));
        std::thread::scope(|scope| {
            for worker in 0..24usize {
                let codec = Arc::clone(&codec);
                let source = Arc::clone(&source);
                let barrier = Arc::clone(&barrier);
                scope.spawn(move || {
                    let mut slots: Vec<_> =
                        source.iter().cloned().map(ShardSlot::new_present).collect();
                    barrier.wait();
                    for iteration in 0..4usize {
                        if worker < 8 {
                            slots[0].mark_missing();
                        } else {
                            let pattern = (worker - 8 + iteration * 7) % 40;
                            slots[pattern % 10].mark_missing();
                            slots[10 + pattern / 10].mark_missing();
                        }
                        codec.reconstruct(&mut slots).unwrap();
                        assert!(slots.iter().zip(source.iter()).all(|(slot, expected)| {
                            slot.is_present() && slot.as_inner() == expected
                        }));
                    }
                });
            }
        });
    }
}
