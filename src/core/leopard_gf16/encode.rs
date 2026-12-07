extern crate alloc;

use alloc::vec::Vec;

#[cfg(feature = "std")]
use crate::core::leopard::{LEOPARD_MAX_CACHED_WORK_BYTES, leopard_work_cache_fits};
#[cfg(feature = "std")]
use crate::core::leopard_cache::TwoEntryCache;
use crate::errors::Error;

use super::ops::{fft_dit2_16, fft_dit4_16, ifft_dit2_16, ifft_dit4_16, slice_xor_u16, xor_shards};
use super::work::FlatWork16;

use super::{
    FftDit16Plan, IfftDit16Plan, LeopardGf16EncodeDriver, LeopardGf16Tables, Stage4Block,
    append_ifft_dit16_plan, build_fft_dit16_plan, build_leopard_gf16_encode_driver,
    ifft_stage4_counts, init_leopard_gf16_tables,
};

#[cfg(feature = "std")]
thread_local! {
    static FLAT_WORK16_CACHE: std::cell::RefCell<TwoEntryCache<(usize, usize), FlatWork16>> =
        const { std::cell::RefCell::new(TwoEntryCache::new(LEOPARD_MAX_CACHED_WORK_BYTES)) };
}

// Two immutable schedules share this per-thread heap budget. Larger plans
// stay local, preserving the previously warmed configurations.
#[cfg(feature = "std")]
const MAX_CACHED_PLAN_BYTES: usize = 1024 * 1024;

type EncodeIfftPlan = IfftDit16Plan<core::ops::Range<usize>>;

struct EncodePlans {
    ifft_blocks: Vec<Stage4Block>,
    first_ifft_plan: EncodeIfftPlan,
    fft_plan: FftDit16Plan,
    later_ifft_plans: Vec<EncodeIfftPlan>,
    remainder_ifft_plan: Option<EncodeIfftPlan>,
}

impl EncodePlans {
    fn new(
        data_shards: usize,
        parity_shards: usize,
        driver: &LeopardGf16EncodeDriver,
        tables: &LeopardGf16Tables,
    ) -> Self {
        let skew = &tables.fft_skew[driver.skew_offset..];
        let remaining = data_shards - driver.mtrunc;
        let full_groups = remaining / driver.m;
        let tail = remaining % driver.m;
        let block_count = |active| {
            let (initial, later) = ifft_stage4_counts(active, driver.m);
            initial + later
        };
        let mut ifft_blocks = Vec::with_capacity(
            block_count(driver.mtrunc) + full_groups * block_count(driver.m) + block_count(tail),
        );
        let first_ifft_plan =
            append_ifft_dit16_plan::<false>(driver.mtrunc, driver.m, skew, &mut ifft_blocks);
        let fft_plan = build_fft_dit16_plan::<false>(parity_shards, driver.m, &tables.fft_skew);
        let mut later_ifft_plans = Vec::with_capacity(full_groups);
        for group in 1..=full_groups {
            later_ifft_plans.push(append_ifft_dit16_plan::<false>(
                driver.m,
                driver.m,
                &skew[group * driver.m..],
                &mut ifft_blocks,
            ));
        }
        let remainder_ifft_plan = (tail != 0).then(|| {
            append_ifft_dit16_plan::<false>(
                tail,
                driver.m,
                &skew[(full_groups + 1) * driver.m..],
                &mut ifft_blocks,
            )
        });
        Self {
            ifft_blocks,
            first_ifft_plan,
            fft_plan,
            later_ifft_plans,
            remainder_ifft_plan,
        }
    }

    #[cfg(feature = "std")]
    fn retained_bytes(&self) -> usize {
        (self.fft_plan.stage4_blocks.capacity() + self.ifft_blocks.capacity())
            * core::mem::size_of::<Stage4Block>()
            + self.later_ifft_plans.capacity() * core::mem::size_of::<EncodeIfftPlan>()
    }
}

#[cfg(feature = "std")]
thread_local! {
    static ENCODE_PLAN_CACHE: std::cell::RefCell<TwoEntryCache<(usize, usize), EncodePlans>> =
        const { std::cell::RefCell::new(TwoEntryCache::new(MAX_CACHED_PLAN_BYTES)) };
}

// The u16 butterflies operate directly on work lanes and need no scratch.
// Check the actual work allocation before returning it to the thread cache.
#[cfg(feature = "std")]
fn cache_encode_work(work: FlatWork16, lane_len: usize) {
    let bytes = work.allocated_bytes();
    let key = (work.lanes(), lane_len);
    FLAT_WORK16_CACHE.with(|cache| cache.borrow_mut().insert(key, work, bytes));
}

pub(crate) fn encode_with_tables16<T: AsRef<[u8]>, U: AsRef<[u8]> + AsMut<[u8]>>(
    data_shards: usize,
    parity_shards: usize,
    data: &[T],
    parity: &mut [U],
) -> Result<LeopardGf16EncodeDriver, Error> {
    let tables = init_leopard_gf16_tables();
    if data.len() != data_shards || parity.len() != parity_shards {
        return Err(Error::TooFewShards);
    }
    let shard_size = data
        .first()
        .map(|shard| shard.as_ref().len())
        .ok_or(Error::TooFewShards)?;
    let driver = build_leopard_gf16_encode_driver(data_shards, parity_shards, shard_size)?;

    let shard_u16_len = shard_size / 2;

    let chunk_cap = core::cmp::min(shard_u16_len, driver.chunk_size);
    let needed_lanes = driver.work_slices;
    let needed_lane_len = chunk_cap;

    // An oversized call uses only local resources, preserving the normal warm
    // configuration (including its immutable plan) in this thread's caches.
    #[cfg(feature = "std")]
    let cacheable = leopard_work_cache_fits(
        needed_lanes
            .saturating_mul(needed_lane_len)
            .saturating_mul(core::mem::size_of::<u16>()),
        0,
    );

    #[cfg(feature = "std")]
    let plans = if cacheable {
        ENCODE_PLAN_CACHE
            .with(|cache| cache.borrow_mut().take(&(data_shards, parity_shards)))
            .unwrap_or_else(|| EncodePlans::new(data_shards, parity_shards, &driver, tables))
    } else {
        EncodePlans::new(data_shards, parity_shards, &driver, tables)
    };
    #[cfg(not(feature = "std"))]
    let plans = EncodePlans::new(data_shards, parity_shards, &driver, tables);

    #[cfg(feature = "std")]
    let cached_work = if cacheable {
        FLAT_WORK16_CACHE.with(|cache| cache.borrow_mut().take(&(needed_lanes, needed_lane_len)))
    } else {
        None
    };
    #[cfg(feature = "std")]
    let mut flat_work =
        cached_work.unwrap_or_else(|| FlatWork16::new(needed_lanes, needed_lane_len));
    #[cfg(not(feature = "std"))]
    let mut flat_work = FlatWork16::new(needed_lanes, needed_lane_len);

    // Each IFFT group initializes every active lane: input lanes are converted
    // directly from bytes, partial radix-4 groups and trailing lanes are zeroed.
    // All chunk boundaries are multiples of 32 elements (64 user bytes), so the
    // per-chunk conversion preserves the split layout without full-shard copies.

    let work_size = core::cmp::min(driver.m * 2, flat_work.lanes());
    // The callback owns these disjoint views for the whole operation. Only the
    // final short chunk narrows them; the FlatWork metadata keeps its capacity.
    flat_work.with_lane_views(work_size, chunk_cap, |work_views| {
        let mut offset = 0usize;
        while offset < shard_u16_len {
            let end = core::cmp::min(offset + driver.chunk_size, shard_u16_len);
            let size = end - offset;
            if size < chunk_cap {
                debug_assert_eq!(end, shard_u16_len);
                super::super::leopard::truncate_lane_views(work_views, size);
            }

            ifft_dit_encoder16_with_plan(
                data,
                &plans.first_ifft_plan,
                &plans.ifft_blocks,
                &mut work_views[..driver.m],
                None,
                offset..end,
                tables,
            );

            let mut group_offset = driver.m;
            for plan in &plans.later_ifft_plans {
                let (xor_dst, temp_work) = work_views[..work_size].split_at_mut(driver.m);
                ifft_dit_encoder16_with_plan(
                    &data[group_offset..],
                    plan,
                    &plans.ifft_blocks,
                    temp_work,
                    Some(xor_dst),
                    offset..end,
                    tables,
                );
                group_offset += driver.m;
            }

            if let Some(plan) = plans.remainder_ifft_plan.as_ref() {
                let (xor_dst, temp_work) = work_views[..work_size].split_at_mut(driver.m);
                ifft_dit_encoder16_with_plan(
                    &data[group_offset..],
                    plan,
                    &plans.ifft_blocks,
                    temp_work,
                    Some(xor_dst),
                    offset..end,
                    tables,
                );
            }

            fft_dit16_with_plan(&mut work_views[..driver.m], &plans.fft_plan, tables);

            // Write parity shards straight into user byte layout: the fused
            // de-interleave skips the intermediate split-byte buffer and the
            // second whole-shard pass the split->user conversion used to need.
            for (idx, output) in parity.iter_mut().enumerate() {
                let out_bytes = output.as_mut();
                if out_bytes.is_empty() {
                    continue;
                }
                super::ops::work_u16_to_user_bytes(
                    &work_views[idx][..size],
                    &mut out_bytes[offset * 2..end * 2],
                );
            }
            offset = end;
        }
    });

    #[cfg(feature = "std")]
    if cacheable {
        cache_encode_work(flat_work, needed_lane_len);
    }

    #[cfg(feature = "std")]
    if cacheable {
        let bytes = plans.retained_bytes();
        ENCODE_PLAN_CACHE.with(|cache| {
            cache
                .borrow_mut()
                .insert((data_shards, parity_shards), plans, bytes);
        });
    }

    Ok(driver)
}

pub(in crate::core) fn encode_single_parity(
    data_shards: usize,
    data: &[&[u8]],
    output: &mut [u8],
) -> Result<(), Error> {
    if data.len() != data_shards {
        return Err(Error::TooFewShards);
    }
    let first = data.first().ok_or(Error::TooFewShards)?;
    super::super::leopard::validate_leopard_shard_len(first.len())?;
    if output.is_empty() {
        return Ok(());
    }

    // With one parity shard both transforms have width one. XOR commutes
    // with the byte permutation into and out of the FFT workspace.
    let output = &mut output[..first.len()];
    if (128..4096).contains(&output.len()) {
        // Seed short stripes directly to avoid copying the first shard.
        match data {
            [a, b] => {
                for ((dst, a), b) in output.iter_mut().zip(*a).zip(*b) {
                    *dst = *a ^ *b;
                }
                return Ok(());
            }
            [a, b, c] => {
                for (((dst, a), b), c) in output.iter_mut().zip(*a).zip(*b).zip(*c) {
                    *dst = *a ^ *b ^ *c;
                }
                return Ok(());
            }
            _ => {}
        }
    }
    xor_shards(data.iter().copied(), output, 0);
    Ok(())
}

fn zero_trailing_lanes_16(work: &mut [&mut [u16]], start_lane: usize, count: usize) {
    for i in start_lane..start_lane + count {
        if i < work.len() {
            work[i].fill(0);
        }
    }
}

fn fft_dit16_with_plan(work: &mut [&mut [u16]], plan: &FftDit16Plan, tables: &LeopardGf16Tables) {
    for block in &plan.stage4_blocks {
        dit4_at_16::<true>(work, block, tables);
    }

    let (pairs, _) = work[..2 * plan.final_pairs].as_chunks_mut::<2>();
    for ([a, b], &log_m) in pairs.iter_mut().zip(tables.fft_skew.iter().step_by(2)) {
        fft_dit2_16(a, b, log_m, tables);
    }
}

fn ifft_dit_encoder16_with_plan<T: AsRef<[u8]>>(
    data: &[T],
    plan: &EncodeIfftPlan,
    ifft_blocks: &[Stage4Block],
    work: &mut [&mut [u16]],
    mut xor_dst: Option<&mut [&mut [u16]]>,
    chunk: core::ops::Range<usize>,
    tables: &LeopardGf16Tables,
) {
    let size = chunk.len();
    let bytes = 2 * chunk.start..2 * chunk.end;

    let (initial_blocks, later_blocks) = plan.stage4_slices(ifft_blocks);
    if initial_blocks.is_empty() {
        for (idx, slot) in work.iter_mut().take(plan.mtrunc).enumerate() {
            super::ops::user_bytes_to_work_u16_into(
                &data[idx].as_ref()[bytes.clone()],
                &mut slot[..size],
            );
        }
        zero_trailing_lanes_16(work, plan.mtrunc, plan.m - plan.mtrunc);
    } else {
        for block in initial_blocks {
            let available = core::cmp::min(plan.mtrunc.saturating_sub(block.r()), 4);
            for i in 0..available {
                super::ops::user_bytes_to_work_u16_into(
                    &data[block.r() + i].as_ref()[bytes.clone()],
                    &mut work[block.r() + i][..size],
                );
            }
            for slot in work
                .iter_mut()
                .skip(block.r() + available)
                .take(4usize.saturating_sub(available))
            {
                slot[..size].fill(0);
            }

            dit4_at_16::<false>(work, block, tables);
        }

        zero_trailing_lanes_16(
            work,
            plan.clear_start,
            plan.m.saturating_sub(plan.clear_start),
        );

        for block in later_blocks {
            dit4_at_16::<false>(work, block, tables);
        }
    }

    if let Some(stage) = plan.final_stage {
        for i in 0..stage.dist {
            if i + stage.dist < work.len() {
                let (left, right) = work[i..i + stage.dist + 1].split_at_mut(stage.dist);
                ifft_dit2_16(left[0], right[0], stage.log_m, tables);
            }
        }
    }

    if let Some(xor_dst) = xor_dst.as_mut() {
        for idx in 0..plan.m {
            if idx < work.len() && idx < xor_dst.len() {
                slice_xor_u16(xor_dst[idx], work[idx]);
            }
        }
    }
}

fn dit4_at_16<const FORWARD: bool>(
    work: &mut [&mut [u16]],
    block: &Stage4Block,
    tables: &LeopardGf16Tables,
) {
    let dist = block.dist();
    // Encoder plans place each complete radix-4 block within the m work lanes.
    // The input stage initializes padding lanes before reaching this butterfly.
    let (a, rest) = work[block.r()..block.r() + dist * 4].split_at_mut(dist);
    let (b, rest) = rest.split_at_mut(dist);
    let (c, d) = rest.split_at_mut(dist);
    for (((a, b), c), d) in a.iter_mut().zip(b).zip(c).zip(d) {
        if FORWARD {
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

#[cfg(all(test, feature = "std"))]
mod encode_cache_budget_tests {
    use super::*;
    use crate::core::leopard::LEOPARD_MAX_CACHED_WORK_BYTES;

    fn clear_caches() {
        FLAT_WORK16_CACHE
            .with(|cache| *cache.borrow_mut() = TwoEntryCache::new(LEOPARD_MAX_CACHED_WORK_BYTES));
        ENCODE_PLAN_CACHE
            .with(|cache| *cache.borrow_mut() = TwoEntryCache::new(MAX_CACHED_PLAN_BYTES));
    }

    fn small_cache_pointers() -> (*const u8, *const u8) {
        let work = FLAT_WORK16_CACHE.with(|cache| {
            let cache = cache.borrow();
            let work = cache.get(&(8, 32)).unwrap();
            assert!(work.can_reuse(8, 32));
            work.lane(0).as_ptr().cast::<u8>()
        });
        let plan = ENCODE_PLAN_CACHE.with(|cache| {
            let cache = cache.borrow();
            let plan = cache.get(&(10, 4)).unwrap();
            plan.ifft_blocks.as_ptr().cast::<u8>()
        });
        (work, plan)
    }

    #[test]
    fn nested_encode_and_unwind_release_checked_out_cache_owners() {
        struct Input {
            bytes: Vec<u8>,
            accesses: std::cell::Cell<usize>,
            panic_in_callback: bool,
        }
        impl AsRef<[u8]> for Input {
            fn as_ref(&self) -> &[u8] {
                let accesses = self.accesses.get();
                self.accesses.set(accesses + 1);
                // The first access determines shard length. The next runs from
                // the transform, after the outer owners have left the cache.
                if accesses == 1 {
                    assert!(!self.panic_in_callback, "intentional shard callback panic");
                    let data = vec![vec![7; 64]; 10];
                    let mut parity = vec![vec![0; 64]; 4];
                    encode_with_tables16(10, 4, &data, &mut parity).unwrap();
                }
                &self.bytes
            }
        }

        clear_caches();
        let data: Vec<_> = (0..10).map(|index| vec![index as u8; 64]).collect();
        let mut expected = vec![vec![0; 64]; 4];
        encode_with_tables16(10, 4, &data, &mut expected).unwrap();
        for panic_in_callback in [false, true] {
            let inputs: Vec<_> = data
                .iter()
                .map(|bytes| Input {
                    bytes: bytes.clone(),
                    accesses: std::cell::Cell::new(0),
                    panic_in_callback,
                })
                .collect();
            let mut parity = vec![vec![0; 64]; 4];
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                encode_with_tables16(10, 4, &inputs, &mut parity).unwrap();
            }));
            assert!(inputs[0].accesses.get() >= 2);
            assert_eq!(result.is_err(), panic_in_callback);
            if !panic_in_callback {
                assert_eq!(parity, expected);
            }
            // A subsequent call can safely recover after either nested use or
            // unwinding, and fully overwrites any old transform contents.
            encode_with_tables16(10, 4, &data, &mut parity).unwrap();
            assert_eq!(parity, expected);
        }
    }

    #[test]
    fn oversized_encode_preserves_small_warm_buffers_and_plan() {
        clear_caches();
        let data: Vec<_> = (0..10).map(|index| vec![index as u8; 64]).collect();
        let mut parity = vec![vec![0; 64]; 4];
        encode_with_tables16(10, 4, &data, &mut parity).unwrap();
        let expected = parity.clone();
        let warmed = small_cache_pointers();
        encode_with_tables16(10, 4, &data, &mut parity).unwrap();
        assert_eq!(small_cache_pointers(), warmed);

        // The active work allocation exceeds the budget, so none of the
        // oversized call's resources may replace the small warm cache.
        let large_data = vec![vec![0x5a; 65536]; 4];
        let mut large_parity = vec![vec![0; 65536]; 64];
        let driver = encode_with_tables16(4, 64, &large_data, &mut large_parity).unwrap();
        let lane_len = (driver.shard_size / core::mem::size_of::<u16>()).min(driver.chunk_size);
        let work_bytes = driver.work_slices * lane_len * core::mem::size_of::<u16>();
        assert!(work_bytes > LEOPARD_MAX_CACHED_WORK_BYTES);
        assert!(!leopard_work_cache_fits(work_bytes, 0));
        assert_eq!(small_cache_pointers(), warmed);

        parity.iter_mut().for_each(|shard| shard.fill(0xa5));
        encode_with_tables16(10, 4, &data, &mut parity).unwrap();
        assert_eq!(parity, expected);
        assert_eq!(small_cache_pointers(), warmed);
    }

    #[test]
    fn cache_return_accounts_for_the_actual_work_allocation() {
        clear_caches();
        let exact = FlatWork16::new(64, 32 * 1024);
        assert_eq!(exact.allocated_bytes(), LEOPARD_MAX_CACHED_WORK_BYTES);
        cache_encode_work(exact, 32 * 1024);
        FLAT_WORK16_CACHE.with(|cache| {
            assert_eq!(
                cache
                    .borrow()
                    .get(&(64, 32 * 1024))
                    .unwrap()
                    .allocated_bytes(),
                LEOPARD_MAX_CACHED_WORK_BYTES
            );
        });

        clear_caches();
        let oversized = FlatWork16::new(64, 32 * 1024 + 32);
        assert!(oversized.allocated_bytes() > LEOPARD_MAX_CACHED_WORK_BYTES);
        cache_encode_work(oversized, 32 * 1024 + 32);
        FLAT_WORK16_CACHE.with(|cache| assert_eq!(cache.borrow().retained_bytes(), 0));
    }
}

#[cfg(test)]
#[test]
fn encode_inverse_plans_address_their_own_blocks() {
    let tables = init_leopard_gf16_tables();
    for (data_shards, parity_shards) in [(3, 8), (17, 8), (32, 16), (1024, 1), (1024, 32)] {
        let driver = build_leopard_gf16_encode_driver(data_shards, parity_shards, 64).unwrap();
        let plans = EncodePlans::new(data_shards, parity_shards, &driver, tables);
        let groups = core::iter::once(&plans.first_ifft_plan)
            .chain(&plans.later_ifft_plans)
            .chain(&plans.remainder_ifft_plan);
        let mut next_block = 0;
        let mut group_count = 0;
        for (group, plan) in groups.enumerate() {
            group_count += 1;
            assert_eq!(plan.stage4_blocks.start, next_block);
            next_block = plan.stage4_blocks.end;
            let (initial, later) = plan.stage4_slices(&plans.ifft_blocks);
            let skew = &tables.fft_skew[driver.skew_offset + group * driver.m..];
            for block in initial.iter().chain(later) {
                let first = block.r() + block.dist();
                assert_eq!(block.log_m01, skew[first]);
                assert_eq!(block.log_m02, skew[first + block.dist()]);
                assert_eq!(block.log_m23, skew[first + 2 * block.dist()]);
            }
            if let Some(stage) = plan.final_stage {
                assert_eq!(stage.log_m, skew[stage.dist]);
            }
        }
        assert_eq!(next_block, plans.ifft_blocks.len());
        assert_eq!(group_count, data_shards.div_ceil(driver.m));
    }
}
