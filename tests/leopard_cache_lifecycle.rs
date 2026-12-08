//! Controlled cache-pressure experiment, not a timing or RSS benchmark.
#![cfg(all(feature = "std", target_endian = "little"))]

use rustfs_erasure_codec::{CodecFamily, CodecOptions, ShardSlot, galois_8::ReedSolomon};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Barrier};

// Track successful allocation sizes for the entire process lifetime. Starting
// live accounting at the measurement gate would miscount frees of warm caches.
static LIVE: AtomicUsize = AtomicUsize::new(0);
static ENABLED: AtomicBool = AtomicBool::new(false);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);
static REQUESTED: AtomicUsize = AtomicUsize::new(0);
static WORKSPACE_REQUESTS: AtomicUsize = AtomicUsize::new(0);
static REQUESTS_OF_512: AtomicUsize = AtomicUsize::new(0);

struct Counter;
#[global_allocator]
static COUNTER: Counter = Counter;

fn add_live(bytes: usize) {
    let live = LIVE.fetch_add(bytes, SeqCst) + bytes;
    if ENABLED.load(SeqCst) {
        PEAK.fetch_max(live, SeqCst);
    }
}
fn request(bytes: usize, align: usize) {
    if ENABLED.load(SeqCst) {
        CALLS.fetch_add(1, SeqCst);
        REQUESTED.fetch_add(bytes, SeqCst);
        // The 10+4 GF16 fixture has 16 lanes. The alignment distinguishes
        // its flat workspace from a 1 MiB output buffer.
        if bytes == 16 * LEN && align == 64 {
            WORKSPACE_REQUESTS.fetch_add(1, SeqCst);
        }
        if bytes == 512 {
            REQUESTS_OF_512.fetch_add(1, SeqCst);
        }
    }
}
// SAFETY: the original pointer/layout contracts are forwarded to System. Only
// successful requests alter live sizes; failed realloc retains the old charge.
// Bookkeeping uses scalar atomics, allocates nothing, and never reads payloads.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        request(layout.size(), layout.align());
        // SAFETY: forward the unchanged valid allocation layout.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            add_live(layout.size());
        }
        ptr
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        request(layout.size(), layout.align());
        // SAFETY: preserve the original layout and zero-initialization contract.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            add_live(layout.size());
        }
        ptr
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        request(new_size, layout.align());
        // SAFETY: the caller supplies the live System allocation and valid size.
        let result = unsafe { System.realloc(ptr, layout, new_size) };
        if !result.is_null() {
            if new_size >= layout.size() {
                add_live(new_size - layout.size());
            } else {
                LIVE.fetch_sub(layout.size() - new_size, SeqCst);
            }
        }
        result
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), SeqCst);
        // SAFETY: forward the original live allocation and matching layout.
        unsafe { System.dealloc(ptr, layout) };
    }
}

#[derive(Debug)]
struct Sample {
    before: usize,
    peak: usize,
    after: usize,
    calls: usize,
    requested: usize,
    workspace_requests: usize,
    requests_of_512: usize,
}
impl Sample {
    fn retained_delta(&self) -> i128 {
        self.after as i128 - self.before as i128
    }
    fn peak_extra(&self) -> usize {
        self.peak - self.before
    }
}
fn measure(run: impl FnOnce()) -> Sample {
    assert!(!ENABLED.load(SeqCst));
    let before = LIVE.load(SeqCst);
    PEAK.store(before, SeqCst);
    CALLS.store(0, SeqCst);
    REQUESTED.store(0, SeqCst);
    WORKSPACE_REQUESTS.store(0, SeqCst);
    REQUESTS_OF_512.store(0, SeqCst);
    struct Stop;
    impl Drop for Stop {
        fn drop(&mut self) {
            ENABLED.store(false, SeqCst);
        }
    }
    ENABLED.store(true, SeqCst);
    let stop = Stop;
    run();
    drop(stop);
    Sample {
        before,
        peak: PEAK.load(SeqCst),
        after: LIVE.load(SeqCst),
        calls: CALLS.load(SeqCst),
        requested: REQUESTED.load(SeqCst),
        workspace_requests: WORKSPACE_REQUESTS.load(SeqCst),
        requests_of_512: REQUESTS_OF_512.load(SeqCst),
    }
}

fn check_counter() {
    let old = Layout::from_size_align(64, 8).unwrap();
    let zeroed = Layout::from_size_align(32, 8).unwrap();
    // SAFETY: all pointers below are checked, resized with their current
    // layouts, and eventually freed exactly once using their final layouts.
    unsafe {
        let mut ptr = std::alloc::alloc(old);
        assert!(!ptr.is_null());
        let sample = measure(|| {
            let zero = std::alloc::alloc_zeroed(zeroed);
            assert!(!zero.is_null());
            assert_eq!(*zero, 0);
            ptr = std::alloc::realloc(ptr, old, 96);
            assert!(!ptr.is_null());
            ptr = std::alloc::realloc(ptr, Layout::from_size_align(96, 8).unwrap(), 16);
            assert!(!ptr.is_null());
            std::alloc::dealloc(zero, zeroed);
        });
        assert_eq!(sample.calls, 3);
        assert_eq!(sample.requested, 32 + 96 + 16);
        assert_eq!(sample.retained_delta(), -48);
        assert_eq!(sample.peak_extra(), 64);
        std::alloc::dealloc(ptr, Layout::from_size_align(16, 8).unwrap());
    }
}

const POLICY: &str = "preserve_smaller_cache";
const LEN: usize = 64 * 1024;
const PHASES: [(bool, &str); 7] = [
    (false, "small_hit"),
    (true, "oversized_first"),
    (false, "small_after_oversized"),
    (false, "small_hit_again"),
    (true, "oversized_again"),
    (true, "oversized_repeat"),
    (false, "small_after_repeat"),
];

struct Encoded {
    codec: ReedSolomon,
    shards: Vec<Vec<u8>>,
}
impl Encoded {
    fn new(data: usize, parity: usize) -> Self {
        Self::with_shape(data, parity, LEN, 1)
    }

    fn with_shape(data: usize, parity: usize, len: usize, jobs: usize) -> Self {
        let codec = ReedSolomon::with_options(
            data,
            parity,
            CodecOptions::builder()
                .codec_family(CodecFamily::LeopardGF16)
                .max_parallel_jobs(jobs)
                .build(),
        )
        .unwrap();
        let mut shards: Vec<Vec<u8>> = (0..data + parity)
            .map(|row| {
                (0..len)
                    .map(|offset| (row * 37 + offset * 19 + offset / 67) as u8)
                    .collect()
            })
            .collect();
        codec.encode(&mut shards).unwrap();
        Self { codec, shards }
    }
}
struct Recovery {
    expected: Arc<Encoded>,
    slots: Vec<ShardSlot<Vec<u8>>>,
}

#[test]
fn wide_warm_plan_lookup_avoids_owned_mask_requests() {
    const CHILD: &str = "RSE_GF16_BORROWED_LOOKUP_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "wide_warm_plan_lookup_avoids_owned_mask_requests",
                "--test-threads=1",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success(), "isolated borrowed plan lookup failed");
        return;
    }
    let mut samples = Vec::new();
    for data in [252, 253, 300] {
        let fixture = Arc::new(Encoded::with_shape(data, 4, 64, 1));
        let mut recovery = Recovery::new(&fixture);
        for _ in 0..3 {
            assert!(recovery.recover());
        }
        let sample = measure(|| assert!(recovery.recover()));
        println!(
            "GF16_WARM_PLAN_KEY data={data} calls={} requested={} mask_requests={}",
            sample.calls, sample.requested, sample.requests_of_512
        );
        samples.push((data, sample));
    }
    for (data, sample) in samples {
        assert_eq!(sample.requests_of_512, 0, "{data}+4 {sample:?}");
    }
}
impl Recovery {
    fn new(expected: &Arc<Encoded>) -> Self {
        Self {
            expected: expected.clone(),
            slots: expected
                .shards
                .iter()
                .cloned()
                .map(ShardSlot::new_present)
                .collect(),
        }
    }
    // Catch a decoder panic so every worker still reaches the phase barriers;
    // report failure only after joining instead of leaving the parent waiting.
    fn recover(&mut self) -> bool {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let pointer = self.slots[0].as_inner().as_ptr();
            self.slots[0].as_inner_mut().fill(0xa5);
            self.slots[0].mark_missing();
            self.expected.codec.reconstruct(&mut self.slots).is_ok()
                && self.slots[0].as_inner().as_ptr() == pointer
                && self
                    .slots
                    .iter()
                    .zip(&self.expected.shards)
                    .all(|(slot, expected)| slot.is_present() && slot.as_inner() == expected)
        }))
        .unwrap_or(false)
    }
}

#[test]
fn alternating_cache_sizes_report_live_retention_and_concurrent_peaks() {
    const CHILD: &str = "RSE_GF16_CACHE_LIFECYCLE_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "alternating_cache_sizes_report_live_retention_and_concurrent_peaks",
                "--test-threads=1",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(
            status.success(),
            "isolated cache lifecycle experiment failed"
        );
        return;
    }
    check_counter();
    let small = Arc::new(Encoded::new(10, 4));
    let large = Arc::new(Encoded::new(80, 16));
    let scratch_lanes = usize::from(!cfg!(target_arch = "aarch64"));
    #[cfg(target_arch = "x86_64")]
    let scratch_lanes =
        if std::is_x86_feature_detected!("avx2") || std::is_x86_feature_detected!("ssse3") {
            0
        } else {
            scratch_lanes
        };
    // Populate both process-wide immutable decode plans before the workers;
    // workers only warm the small mutable workspace in their own TLS cache.
    let (warm_small, warm_large) = (small.clone(), large.clone());
    assert!(
        std::thread::spawn(move || {
            Recovery::new(&warm_small).recover() && Recovery::new(&warm_large).recover()
        })
        .join()
        .unwrap()
    );
    // Joining also releases the prewarming thread's mutable TLS workspace;
    // only the shared immutable plans survive into either policy experiment.

    for threads in [1, 2, 4] {
        for repetition in 0..3 {
            // Force every worker through parking_lot's blocking path before
            // counting. A warm uncontended decode need not initialize the
            // parking table used by the shared immutable-plan cache's mutex.
            let ready = Arc::new((
                parking_lot::Mutex::new((0, false)),
                parking_lot::Condvar::new(),
                parking_lot::Condvar::new(),
            ));
            let start = Arc::new(Barrier::new(threads + 1));
            let completed = Arc::new(AtomicUsize::new(0));
            let sampled = Arc::new(AtomicUsize::new(0));
            let workers: Vec<_> = (0..threads)
                .map(|_| {
                    let (mut small, mut large) = (Recovery::new(&small), Recovery::new(&large));
                    let (ready, start, completed, sampled) = (
                        ready.clone(),
                        start.clone(),
                        completed.clone(),
                        sampled.clone(),
                    );
                    std::thread::spawn(move || {
                        let mut valid = small.recover();
                        {
                            let mut state = ready.0.lock();
                            state.0 += 1;
                            ready.1.notify_one();
                            while !state.1 {
                                ready.2.wait(&mut state);
                            }
                        }
                        for (phase, (oversized, _)) in PHASES.into_iter().enumerate() {
                            start.wait();
                            // Do not short-circuit later recoveries after an
                            // earlier failure: every phase must still execute.
                            valid &= if oversized {
                                large.recover()
                            } else {
                                small.recover()
                            };
                            completed.fetch_add(1, SeqCst);
                            // Parking for the handoff can itself allocate. Keep
                            // owners alive and use only an atomic wait until the
                            // parent has captured both the peak and final live bytes.
                            while sampled.load(SeqCst) <= phase {
                                std::thread::yield_now();
                            }
                        }
                        valid
                    })
                })
                .collect();
            {
                let mut state = ready.0.lock();
                while state.0 != threads {
                    ready.1.wait(&mut state);
                }
                // Each worker still holds the mutex until wait has registered
                // its parking state and unlocked it. This guarantees all TLS
                // parking data and hash-table growth precede the sample gate.
                state.1 = true;
                assert_eq!(ready.2.notify_all(), threads);
            }
            let mut invalid_sample = None;
            for (phase, (oversized, name)) in PHASES.into_iter().enumerate() {
                let sample = measure(|| {
                    start.wait();
                    while completed.load(SeqCst) < (phase + 1) * threads {
                        std::thread::yield_now();
                    }
                });
                // Every phase retains the original small per-thread workspace.
                let retained = 0;
                // Tiny per-thread synchronization metadata can be initialized
                // on first contention. Keep a bounded allowance, not an exact
                // process-wide peak target that depends on worker overlap.
                // The single staged output fits in the warmed thread cache
                // even when the transform workspace is oversized.
                let payload = if oversized {
                    threads * (128 + scratch_lanes) * LEN
                } else {
                    0
                };
                println!(
                    "GF16_CACHE_LIFECYCLE policy={POLICY} threads={threads} repetition={repetition} phase={name} oversized={oversized} live_before={} live_peak={} live_after={} retained_delta={} expected_cache_delta={retained} peak_extra={} calls={} requested_bytes={}",
                    sample.before,
                    sample.peak,
                    sample.after,
                    sample.retained_delta(),
                    sample.peak_extra(),
                    sample.calls,
                    sample.requested
                );
                let valid_sample = (sample.retained_delta() - retained).abs() <= 4096
                    && sample.peak >= sample.before.max(sample.after)
                    && (payload..=payload + threads * 4096).contains(&sample.requested)
                    && sample.peak_extra() <= sample.requested;
                if !valid_sample && invalid_sample.is_none() {
                    invalid_sample = Some((name, payload, sample));
                }
                sampled.store(phase + 1, SeqCst);
            }
            for (index, worker) in workers.into_iter().enumerate() {
                assert!(
                    worker.join().unwrap(),
                    "worker {index} did not recover the expected shards"
                );
            }
            assert!(
                invalid_sample.is_none(),
                "cache lifecycle sample exceeded its bounds: threads={threads} repetition={repetition} {invalid_sample:?}",
            );
        }
    }
}

#[test]
fn broadcast_warms_every_worker_for_repeated_parallel_recovery() {
    const CHILD: &str = "RSE_GF16_BROADCAST_WARM_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "broadcast_warms_every_worker_for_repeated_parallel_recovery",
                "--test-threads=1",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success(), "isolated worker-warmup diagnostic failed");
        return;
    }

    const WORKERS: usize = 4;
    fn exercise_every_worker(pool: &rayon::ThreadPool, fixture: &Arc<Encoded>) {
        let mut completed = pool.broadcast(|context| {
            assert_eq!(context.num_threads(), WORKERS);
            assert!(Recovery::new(fixture).recover());
            context.index()
        });
        completed.sort_unstable();
        assert_eq!(completed, (0..WORKERS).collect::<Vec<_>>());
    }

    let small = Arc::new(Encoded::new(10, 4));
    let large = Arc::new(Encoded::with_shape(10, 4, 1024 * 1024, 2));
    // Populate the shared plan outside the pool. Its mutable TLS buffer belongs
    // to this thread and is not a substitute for warming the pool workers.
    assert!(Recovery::new(&small).recover());
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(WORKERS)
        .build()
        .unwrap();
    let mut two_jobs = Recovery::new(&large);
    let cold = measure(|| assert!(pool.install(|| two_jobs.recover())));
    assert!(
        cold.workspace_requests >= 1,
        "cold recovery did not request a worker workspace: {cold:?}"
    );

    let live_before = LIVE.load(SeqCst);
    exercise_every_worker(&pool, &small);
    let live_after = LIVE.load(SeqCst);

    let four_job_codec = ReedSolomon::with_options(
        10,
        4,
        CodecOptions::builder()
            .codec_family(CodecFamily::LeopardGF16)
            .max_parallel_jobs(4)
            .build(),
    )
    .unwrap();
    let four_job_fixture = Arc::new(Encoded {
        codec: four_job_codec,
        shards: large.shards.clone(),
    });
    let mut four_jobs = Recovery::new(&four_job_fixture);
    for (jobs, recovery) in [(2, &mut two_jobs), (4, &mut four_jobs)] {
        for repetition in 0..8 {
            let sample = measure(|| assert!(pool.install(|| recovery.recover())));
            assert_eq!(
                sample.workspace_requests, 0,
                "warm pool requested a worker workspace: jobs={jobs}, repetition={repetition}, sample={sample:?}"
            );
        }
    }

    // Oversized serial recovery uses local work and preserves each worker's
    // small cache. Both parallel job counts remain warm without another broadcast.
    let oversized = Arc::new(Encoded::new(80, 16));
    exercise_every_worker(&pool, &oversized);
    let after_oversized_two_jobs = measure(|| assert!(pool.install(|| two_jobs.recover())));
    assert_eq!(
        after_oversized_two_jobs.workspace_requests, 0,
        "oversized recovery evicted a warm worker workspace: {after_oversized_two_jobs:?}"
    );
    let after_oversized_four_jobs = measure(|| assert!(pool.install(|| four_jobs.recover())));
    assert_eq!(
        after_oversized_four_jobs.workspace_requests, 0,
        "four-job recovery lost a warm workspace: {after_oversized_four_jobs:?}"
    );
    println!(
        "GF16_WORKER_WARMUP workers={WORKERS} cold_workspace_requests={} cold_requested_bytes={} cold_live_delta={} broadcast_live_delta={} subsequent_calls=16 after_oversized_two_jobs_workspace_requests={} after_oversized_four_jobs_workspace_requests={}",
        cold.workspace_requests,
        cold.requested,
        cold.retained_delta(),
        live_after as i128 - live_before as i128,
        after_oversized_two_jobs.workspace_requests,
        after_oversized_four_jobs.workspace_requests
    );
}
