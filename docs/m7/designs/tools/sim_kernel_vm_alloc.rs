//! Heap requests of the steady `SimKernelVM` step. The suite itself forbids unsafe code, so the counting
//! allocator lives here. `test_m7_sim_kernel_vm.py` builds and runs this file.
//!
//! One worker runs the L4 tick (64 chunks and the canonical merge), the MobileCompact merge in batches,
//! sparse citizen dispatch with its canonical merge and an ordered floating tree, and the L5 frame with its drain.
//! After three warm-up steps, 50 more steps must make no request.
//! Starting worker threads is outside the claim.
#[allow(dead_code)]
#[path = "sim_kernel_vm_v1.rs"]
mod vm;

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use vm::*;

static REQUESTS: AtomicU64 = AtomicU64::new(0);

struct Counter;
#[global_allocator]
static ALLOCATOR: Counter = Counter;

// SAFETY: every call is forwarded unchanged to System; the counter neither allocates nor panics.
unsafe impl GlobalAlloc for Counter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        REQUESTS.fetch_add(1, Relaxed);
        // SAFETY: the caller upholds the contract of `alloc`.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        REQUESTS.fetch_add(1, Relaxed);
        // SAFETY: the same contract as `alloc`.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        // SAFETY: the pointer came from System with this layout.
        unsafe { System.dealloc(p, layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        REQUESTS.fetch_add(1, Relaxed);
        // SAFETY: the pointer came from System with this layout.
        unsafe { System.realloc(p, layout, new) }
    }
}

fn main() {
    let l4_kernel = compile_l4_seeker_kernel(128, 64, false);
    let l5_kernel = compile_l5_stage_flock_kernel();
    let (citizens, district) = citizen_fixture();
    let (tree_rows, tree) = citizen_tree_fixture();
    let mut l4 = L4SimWorld::new(&generate_l4_entities(L4_NUM_ENTITIES));
    let mut l5 = L5StageWorld::new(&generate_l5_particles(L5_NUM_PARTICLES));
    let mut acc = vec![SimCmd32::default(); 2_048];
    let mut keys = vec![0u64; 2_048];
    let mut rf = VmRegisterFile::default();
    let (mut u4, u5) = (SimUniforms::for_job(1), SimUniforms::for_job(2));
    let mut emitted = 0usize;

    let mut step = |tick: u64| {
        u4.sim_tick = tick;
        for slot in &l4.slots {
            execute_l4_chunk_vm(&mut slot.lock().unwrap(), &l4_kernel, &u4, &mut rf, 128);
        }
        l4.finalize_tick(tick);
        let mut job = McCmdAccumulator { acc: &mut acc, keys: &mut keys, count: 0, overflowed: false };
        for (c, slot) in l4.slots.iter().take(32).enumerate() {
            job.drain_chunk(c, &slot.lock().unwrap().slab);
        }
        emitted += l4.merged_cmd_count + job.finish().count();
        let visit = CitizenJob {
            chunks: &citizens, rows: L4_NUM_ENTITIES, kernel: &district, uniforms: &u4,
            session: SessionProfile::MobileCompact, grants: district.header().required_grants_mask,
            confirmed: true, control_tick: tick,
        };
        let mut fuel = COMPUTE_FUEL_MC;
        let report = visit.dispatch(&mut fuel, &mut rf, &mut job).unwrap();
        assert_eq!(report.packets, 10);
        assert_eq!(black_box(job.finish().count()), 1152);
        let tree_job = CitizenJob { chunks: &tree_rows, kernel: &tree, grants: tree.header().required_grants_mask, ..visit };
        let report = tree_job.dispatch(&mut fuel, &mut rf, &mut job).unwrap();
        assert_eq!((report.packets, report.projected_tree_adds), (4, 1152));
        assert!(black_box(report.reductions.sum_hp_f32) > 0.0);
        l5.frame.clear();
        for slot in &l5.slots {
            let mut slot = slot.lock().unwrap();
            execute_l5_chunk_vm(&mut slot, &l5_kernel, &u5, &mut rf, L5_MAX_CMDS_PER_CHUNK);
            l5.frame.drain(&slot.slab);
        }
        emitted += l5.frame.count;
    };
    (1..=3).for_each(&mut step);
    let warm = REQUESTS.load(Relaxed);
    (4..=53).for_each(&mut step);
    let steady = REQUESTS.load(Relaxed) - warm;

    // The counter sees a request when there is one
    drop(black_box(vec![1u8; black_box(64)]));
    let control = REQUESTS.load(Relaxed) - warm - steady;
    assert!(emitted > 0 && control == 1, "emitted {emitted}, control {control}");
    println!("steps=50 heap_requests={steady} control={control}");
    if steady != 0 {
        std::process::exit(1);
    }
}
