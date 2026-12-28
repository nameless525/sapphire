// Sapphire Engine M7 — PhysicsCore v2 Real Rust <-> C++ Jolt 5.7.0 FFI Driver
// Compiled with: rustc --edition=2021 -O -C lto=off -C llvm-args=-fp-contract=off
// Links against libjolt_v2_bridge.a (-fno-lto, __attribute__((noinline))) + real libJolt.a.
// Runs J1 directly across the real extern "C" Rust <-> C++ FFI boundary, plus J2..J6.
// Exit code: 0 correct, 1 correctness failure, 2 bad argument. A saving only gets a label.

use std::ffi::c_void;
use std::hint::black_box;
use std::mem::size_of;
use std::time::Instant;

/// A target, not a gate: only `savings_label` reads it.
const SAVINGS_TARGET_PCT: f64 = 70.0;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
struct J1BodyPoseC {
    px: f64,
    py: f64,
    pz: f64,
    rx: f32,
    ry: f32,
    rz: f32,
    rw: f32,
    vx: f32,
    vy: f32,
    vz: f32,
    wx: f32,
    wy: f32,
    wz: f32,
}

#[repr(C)]
struct J1CmdSoaC {
    body_ids: *const u32,
    vx: *const f32,
    vy: *const f32,
    vz: *const f32,
    count: u32,
}

#[repr(C)]
struct J1DirtyRingOutC {
    entity_indices: *mut u32,
    px: *mut f64,
    py: *mut f64,
    pz: *mut f64,
    rx: *mut f32,
    ry: *mut f32,
    rz: *mut f32,
    rw: *mut f32,
    vx: *mut f32,
    vy: *mut f32,
    vz: *mut f32,
    wx: *mut f32,
    wy: *mut f32,
    wz: *mut f32,
    capacity: u32,
    out_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct JWorkloadResultC {
    baseline_us: f64,
    optimized_us: f64,
    cpu_saved_pct: f64,
    work_saved_pct: f64,
    mem_saved_pct: f64,
    baseline_work: u64,
    optimized_work: u64,
    mem_baseline_bytes: u64,
    mem_optimized_bytes: u64,
    steady_allocs: u64,
    arena_hits: u64,
    temp_peak_bytes: u64,
    state_digest: u64,
    max_err: f64,
    passed: u32,
    parity_ok: u32,
    neg_control_ok: u32,
    reserved_u32: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct J2DetResultC {
    base: JWorkloadResultC,
    hash_w1: u64,
    hash_w2: u64,
    hash_w3: u64,
    hash_w4: u64,
    hash_w8: u64,
    memcmp_all_zero: u32,
    ticks_verified: u32,
    worker_fp_entries: u32,
    worker_fp_expected: u32,
    awake_ticks: u32,
    large_island_ticks: u32,
    threads_seen_w8: u32,
    perturbation_seen: u32,
    callbacks_wrong_fp_mode: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct J3SplitC {
    baseline_err_m: f64,
    formula_err_m: f64,
    f32_position_err_m: f64,
    formula_wheels: u32,
    wheels_on_moving_boxes: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct J4SplitC {
    tier1_us: f64,
    tier2_controller_us: f64,
    tier2_batch_us: f64,
    contact_budget_bytes: u64,
    tier2_fallbacks: u32,
    lane_high_water_bytes: u32,
    move_scratch_peak_bytes: u32,
    move_contacts_max: u32,
    move_hit_overflows: u32,
    stick_scratch_peak_bytes: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct J6SceneC {
    ticks: u32,
    frames: u32,
    awake_max: u32,
    pairs_max: u32,
    points: u32,
    delta_min: u32,
    delta_p50: u32,
    delta_p95: u32,
    delta_max: u32,
    gap_max: u32,
    pool_high: u32,
    image_high: u32,
    overlay_high: u32,
    late_frames: u32,
    unpredicted_frames: u32,
    steps_max: u32,
    back_past_confirmed_max: u32,
    exact: u32,
}

// The order of kSessionScenes in jolt_v2_rollback.cpp.
const J6_SCENES: [&str; 10] = [
    "fight",
    "collapse_32",
    "fight_and_collapse_32",
    "vehicle_crash",
    "joints",
    "mobile_peak_200",
    "dense_pen_200",
    "collapse_128",
    "fight_and_collapse_128",
    "desktop_pen_1212",
];
const J6_SESSION_CONTROLS: u32 = 127;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct J6RollbackResultC {
    base: JWorkloadResultC,
    group_scratch_peak_bytes: u64,
    stock_snapshot_bytes: u64,
    delta_snapshot_bytes: u64,
    delta_wakes_bytes: u64,
    pool_bytes: u64,
    restore_image_bytes: u64,
    overlay_bytes: u64,
    restore_m8_us: f64,
    eq_m1_k_k1_k60: u32,
    eq_m4_k_k1_k60: u32,
    eq_m8_k_k1_k60: u32,
    eq_wakes: u32,
    limit_kept: u32,
    damage_refused: u32,
    slept_in_window: u32,
    group_tap_points: u32,
    contacts_at_k: u32,
    force_refused: u32,
    character_records: u32,
    character_fields_missing: u32,
    session_controls: u32,
    reserved_u32: u32,
    scenes: [J6SceneC; 10],
}

// jolt_v2_abi.h asserts the same sizes.
const _: () = assert!(size_of::<J1BodyPoseC>() == 64);
const _: () = assert!(size_of::<JWorkloadResultC>() == 128);
const _: () = assert!(size_of::<J2DetResultC>() == 208);
const _: () = assert!(size_of::<J3SplitC>() == 32);
const _: () = assert!(size_of::<J4SplitC>() == 56);
const _: () = assert!(size_of::<J6SceneC>() == 72);
const _: () = assert!(size_of::<J6RollbackResultC>() == 968);

extern "C" {
    fn jolt_v2_init_runtime() -> u32;
    fn jolt_v2_shutdown_runtime();

    fn j1_world_create(num_bodies: u32, seed: u32) -> *mut c_void;
    fn j1_world_destroy(w: *mut c_void);
    fn j1_world_get_body_id(w: *const c_void, idx: u32) -> u32;
    fn j1_world_remove_all_dynamic(w: *mut c_void);
    fn j1_world_add_body_single(w: *mut c_void, body_id: u32);
    fn j1_world_add_bodies_batch(w: *mut c_void, body_ids: *const u32, count: u32);
    fn j1_world_set_vel_single(w: *mut c_void, body_id: u32, vx: f32, vy: f32, vz: f32);
    fn j1_world_get_pose_single(w: *const c_void, body_id: u32, out_pose: *mut J1BodyPoseC);
    fn j1_world_commit_commands_soa(w: *mut c_void, cmds: *const J1CmdSoaC);
    fn j1_world_export_dirty_soa(w: *const c_void, out_ring: *mut J1DirtyRingOutC) -> u32;
    fn j1_world_step_tick(w: *mut c_void, arm_alloc_guard: u32) -> u32;
    fn j1_world_num_active(w: *const c_void) -> u32;
    fn j1_world_state_hash(w: *const c_void) -> u64;
    fn j1_worlds_state_equal(a: *const c_void, b: *const c_void) -> u32;
    fn j1_world_steady_allocs(w: *const c_void) -> u64;
    fn j1_world_arena_hits(w: *const c_void) -> u64;
    fn j1_world_temp_peak(w: *const c_void) -> u64;

    fn jolt_v2_run_j2(out: *mut J2DetResultC);
    fn jolt_v2_run_j3(out: *mut JWorkloadResultC, split: *mut J3SplitC);
    fn jolt_v2_run_j4(out: *mut JWorkloadResultC, split: *mut J4SplitC);
    fn jolt_v2_run_j5(out: *mut JWorkloadResultC);
    fn jolt_v2_run_j6(out: *mut J6RollbackResultC);
}

/// The rows that one export writes: an entity index and the 13 pose and velocity columns.
struct DirtyRing {
    idx: Vec<u32>,
    px: Vec<f64>,
    py: Vec<f64>,
    pz: Vec<f64>,
    rx: Vec<f32>,
    ry: Vec<f32>,
    rz: Vec<f32>,
    rw: Vec<f32>,
    vx: Vec<f32>,
    vy: Vec<f32>,
    vz: Vec<f32>,
    wx: Vec<f32>,
    wy: Vec<f32>,
    wz: Vec<f32>,
}

impl DirtyRing {
    fn new(rows: usize) -> Self {
        Self {
            idx: vec![0; rows],
            px: vec![0.0; rows],
            py: vec![0.0; rows],
            pz: vec![0.0; rows],
            rx: vec![0.0; rows],
            ry: vec![0.0; rows],
            rz: vec![0.0; rows],
            rw: vec![0.0; rows],
            vx: vec![0.0; rows],
            vy: vec![0.0; rows],
            vz: vec![0.0; rows],
            wx: vec![0.0; rows],
            wy: vec![0.0; rows],
            wz: vec![0.0; rows],
        }
    }

    fn allocated_bytes(&self) -> u64 {
        let row = size_of::<u32>() + 3 * size_of::<f64>() + 10 * size_of::<f32>();
        (self.idx.len() * row) as u64
    }

    fn view(&mut self) -> J1DirtyRingOutC {
        J1DirtyRingOutC {
            entity_indices: self.idx.as_mut_ptr(),
            px: self.px.as_mut_ptr(),
            py: self.py.as_mut_ptr(),
            pz: self.pz.as_mut_ptr(),
            rx: self.rx.as_mut_ptr(),
            ry: self.ry.as_mut_ptr(),
            rz: self.rz.as_mut_ptr(),
            rw: self.rw.as_mut_ptr(),
            vx: self.vx.as_mut_ptr(),
            vy: self.vy.as_mut_ptr(),
            vz: self.vz.as_mut_ptr(),
            wx: self.wx.as_mut_ptr(),
            wy: self.wy.as_mut_ptr(),
            wz: self.wz.as_mut_ptr(),
            capacity: self.idx.len() as u32,
            out_count: 0,
        }
    }

    fn row(&self, k: usize) -> (usize, J1BodyPoseC) {
        let pose = J1BodyPoseC {
            px: self.px[k],
            py: self.py[k],
            pz: self.pz[k],
            rx: self.rx[k],
            ry: self.ry[k],
            rz: self.rz[k],
            rw: self.rw[k],
            vx: self.vx[k],
            vy: self.vy[k],
            vz: self.vz[k],
            wx: self.wx[k],
            wy: self.wy[k],
            wz: self.wz[k],
        };
        (self.idx[k] as usize, pose)
    }

    fn apply(&self, rows: usize, mirror: &mut [J1BodyPoseC]) {
        for k in 0..rows {
            let (entity, pose) = self.row(k);
            mirror[entity] = pose;
        }
    }
}

#[inline(never)]
fn rust_j1_baseline_stream_and_sync(
    w: *mut c_void,
    body_ids: &[u32],
    cmd_ids: &[u32],
    cmd_vx: &[f32],
    cmd_vy: &[f32],
    cmd_vz: &[f32],
    mirror: &mut [J1BodyPoseC],
    sync_iters: usize,
) -> (u64, u64) {
    let mut ffi_calls: u64 = 0;
    unsafe {
        // 1) Streaming add: 1,000 scalar extern "C" BodyInterface::AddBody calls
        for &id in body_ids.iter().take(1000) {
            j1_world_add_body_single(w, black_box(id));
            ffi_calls += 1;
        }
        // Re-add remaining 24 so world has all 1024 bodies
        for &id in body_ids.iter().skip(1000) {
            j1_world_add_body_single(w, black_box(id));
            ffi_calls += 1;
        }
        // 2) Per-tick scalar FFI command commit + full 1,024-body locked pose mirror
        for _ in 0..sync_iters {
            for i in 0..cmd_ids.len() {
                j1_world_set_vel_single(
                    w,
                    black_box(cmd_ids[i]),
                    black_box(cmd_vx[i]),
                    black_box(cmd_vy[i]),
                    black_box(cmd_vz[i]),
                );
                ffi_calls += 1;
            }
            for (i, &id) in body_ids.iter().enumerate() {
                j1_world_get_pose_single(w, black_box(id), &mut mirror[i] as *mut J1BodyPoseC);
                ffi_calls += 1;
            }
        }
    }
    let checksum = mirror[0].px.to_bits() ^ mirror[63].py.to_bits() ^ mirror[1023].pz.to_bits();
    (black_box(checksum), ffi_calls)
}

#[inline(never)]
fn rust_j1_optimized_stream_and_sync(
    w: *mut c_void,
    body_ids: &[u32],
    cmd_soa: &J1CmdSoaC,
    ring: &mut DirtyRing,
    mirror: &mut [J1BodyPoseC],
    sync_iters: usize,
) -> (u64, u64) {
    let mut ffi_calls: u64 = 0;
    unsafe {
        // 1) Single bulk AddBodiesPrepare/AddBodiesFinalize FFI call
        j1_world_add_bodies_batch(w, black_box(body_ids.as_ptr()), body_ids.len() as u32);
        ffi_calls += 1;

        // 2) Per-tick 1 SoA command commit + 1 DirtySyncRing export
        for _ in 0..sync_iters {
            j1_world_commit_commands_soa(w, black_box(cmd_soa as *const J1CmdSoaC));
            ffi_calls += 1;
            let mut view = ring.view();
            let n = j1_world_export_dirty_soa(w, &mut view) as usize;
            ffi_calls += 1;
            ring.apply(n, mirror);
        }
    }
    let checksum = mirror[0].px.to_bits() ^ mirror[63].py.to_bits() ^ mirror[1023].pz.to_bits();
    (black_box(checksum), ffi_calls)
}

/// Bit equality: 0.0 and -0.0 differ, and a NaN equals itself.
fn mirrors_equal(a: &[J1BodyPoseC], b: &[J1BodyPoseC]) -> bool {
    // J1BodyPoseC is 64 bytes of floats with no padding.
    let bytes = |m: &[J1BodyPoseC]| unsafe { std::slice::from_raw_parts(m.as_ptr().cast::<u8>(), size_of_val(m)).to_vec() };
    bytes(a) == bytes(b)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    let m = v.len() / 2;
    if v.len() % 2 == 1 {
        v[m]
    } else {
        0.5 * (v[m - 1] + v[m])
    }
}

fn run_j1() -> JWorkloadResultC {
    const NUM_BODIES: usize = 1024;
    const NUM_CMDS: usize = 64;
    const SYNC_ITERS: usize = 16;

    let w_a = unsafe { j1_world_create(NUM_BODIES as u32, 0x1111_2222) };
    let w_b = unsafe { j1_world_create(NUM_BODIES as u32, 0x1111_2222) };

    let mut body_ids_a = vec![0u32; NUM_BODIES];
    let mut body_ids_b = vec![0u32; NUM_BODIES];
    for i in 0..NUM_BODIES {
        body_ids_a[i] = unsafe { j1_world_get_body_id(w_a, i as u32) };
        body_ids_b[i] = unsafe { j1_world_get_body_id(w_b, i as u32) };
    }

    let mut cmd_ids_a = vec![0u32; NUM_CMDS];
    let mut cmd_ids_b = vec![0u32; NUM_CMDS];
    let mut cmd_vx = vec![0.0f32; NUM_CMDS];
    let mut cmd_vy = vec![0.0f32; NUM_CMDS];
    let mut cmd_vz = vec![0.0f32; NUM_CMDS];
    for i in 0..NUM_CMDS {
        cmd_ids_a[i] = body_ids_a[i];
        cmd_ids_b[i] = body_ids_b[i];
        cmd_vx[i] = 0.5 + (i as f32) * 0.01;
        cmd_vy[i] = 0.25;
        cmd_vz[i] = -0.3 + (i as f32) * 0.005;
    }

    let mut mirror_base = vec![J1BodyPoseC::default(); NUM_BODIES];
    let mut mirror_opt = vec![J1BodyPoseC::default(); NUM_BODIES];
    let mut ring = DirtyRing::new(NUM_BODIES);

    // Initialize both mirrors from tick-0 initial poses
    unsafe {
        for i in 0..NUM_BODIES {
            j1_world_get_pose_single(w_a, body_ids_a[i], &mut mirror_base[i]);
            mirror_opt[i] = mirror_base[i];
        }
    }

    let cmd_soa_b = J1CmdSoaC {
        body_ids: cmd_ids_b.as_ptr(),
        vx: cmd_vx.as_ptr(),
        vy: cmd_vy.as_ptr(),
        vz: cmd_vz.as_ptr(),
        count: NUM_CMDS as u32,
    };

    // Warm 1 tick
    unsafe {
        j1_world_step_tick(w_a, 0);
        j1_world_step_tick(w_b, 0);
        // Sync mirrors after warmup tick
        for i in 0..NUM_BODIES {
            j1_world_get_pose_single(w_a, body_ids_a[i], &mut mirror_base[i]);
            mirror_opt[i] = mirror_base[i];
        }
    }

    // Commands for 8 ticks, then step until every body sleeps. The tick in which a body falls
    // asleep is the one where an export of active bodies alone loses its last pose.
    const COMMAND_TICKS: u32 = 8;
    const MAX_TICKS: u32 = 600;
    let mut diff_ok = true;
    let mut skipped_row_seen = false;
    let mut all_asleep = false;
    for tick in 0..MAX_TICKS {
        unsafe {
            if tick < COMMAND_TICKS {
                for i in 0..NUM_CMDS {
                    j1_world_set_vel_single(w_a, cmd_ids_a[i], cmd_vx[i], cmd_vy[i], cmd_vz[i]);
                }
                j1_world_commit_commands_soa(w_b, &cmd_soa_b);
            }

            // Step both with the allocation guard armed
            if j1_world_step_tick(w_a, 1) == 0 || j1_world_step_tick(w_b, 1) == 0 {
                diff_ok = false;
            }

            // Mirror back: scalar full read vs DirtySyncRing sparse read
            for i in 0..NUM_BODIES {
                j1_world_get_pose_single(w_a, body_ids_a[i], &mut mirror_base[i]);
            }
            let mut view = ring.view();
            let n = j1_world_export_dirty_soa(w_b, &mut view) as usize;

            // Control: leave out one row that changed. The comparison below must notice it.
            if !skipped_row_seen {
                let changed = (0..n).map(|k| ring.row(k)).find(|&(e, pose)| mirror_opt[e] != pose);
                if let Some((entity, _)) = changed {
                    let mut short = mirror_opt.clone();
                    ring.apply(n, &mut short);
                    short[entity] = mirror_opt[entity];
                    skipped_row_seen = !mirrors_equal(&short, &mirror_base);
                }
            }
            ring.apply(n, &mut mirror_opt);
            all_asleep = j1_world_num_active(w_a) == 0 && j1_world_num_active(w_b) == 0;
        }
        if !mirrors_equal(&mirror_base, &mirror_opt) {
            diff_ok = false;
        }
        if tick >= COMMAND_TICKS && all_asleep {
            break;
        }
    }

    let state_eq = unsafe { j1_worlds_state_equal(w_a, w_b) } == 1;
    let state_hash = unsafe { j1_world_state_hash(w_b) };
    let steady_allocs = unsafe { j1_world_steady_allocs(w_a) + j1_world_steady_allocs(w_b) };
    let arena_hits = unsafe { j1_world_arena_hits(w_a) + j1_world_arena_hits(w_b) };
    let temp_peak = unsafe { j1_world_temp_peak(w_a).max(j1_world_temp_peak(w_b)) };

    // Paired AB/BA timing with fixture pointer swapping (round & 2) across 2 warmup + 9 measured rounds.
    // This is elapsed time of the add, commit and export calls only: no world is stepped here.
    let mut base_times = Vec::with_capacity(9);
    let mut opt_times = Vec::with_capacity(9);
    let mut base_ffi_calls = 0u64;
    let mut opt_ffi_calls = 0u64;
    let mut sink = 0u64;

    for r in -2..9 {
        let swap_world = (r & 2) != 0;
        let (wb, b_ids, b_cmds, wo, o_ids, o_cmds) = if !swap_world {
            (w_a, &body_ids_a, &cmd_ids_a, w_b, &body_ids_b, &cmd_ids_b)
        } else {
            (w_b, &body_ids_b, &cmd_ids_b, w_a, &body_ids_a, &cmd_ids_a)
        };
        let cmd_soa_o = J1CmdSoaC {
            body_ids: o_cmds.as_ptr(),
            vx: cmd_vx.as_ptr(),
            vy: cmd_vy.as_ptr(),
            vz: cmd_vz.as_ptr(),
            count: NUM_CMDS as u32,
        };

        unsafe {
            j1_world_remove_all_dynamic(wb);
            j1_world_remove_all_dynamic(wo);
        }

        let (tb_us, to_us) = if (r & 1) == 0 {
            let t0 = Instant::now();
            let (c1, fc1) = rust_j1_baseline_stream_and_sync(
                wb,
                b_ids,
                b_cmds,
                &cmd_vx,
                &cmd_vy,
                &cmd_vz,
                &mut mirror_base,
                SYNC_ITERS,
            );
            let dt_b = t0.elapsed().as_secs_f64() * 1e6;

            let t1 = Instant::now();
            let (c2, fc2) = rust_j1_optimized_stream_and_sync(
                wo,
                o_ids,
                &cmd_soa_o,
                &mut ring,
                &mut mirror_opt,
                SYNC_ITERS,
            );
            let dt_o = t1.elapsed().as_secs_f64() * 1e6;
            sink ^= c1 ^ c2;
            base_ffi_calls = fc1;
            opt_ffi_calls = fc2;
            (dt_b, dt_o)
        } else {
            let t1 = Instant::now();
            let (c2, fc2) = rust_j1_optimized_stream_and_sync(
                wo,
                o_ids,
                &cmd_soa_o,
                &mut ring,
                &mut mirror_opt,
                SYNC_ITERS,
            );
            let dt_o = t1.elapsed().as_secs_f64() * 1e6;

            let t0 = Instant::now();
            let (c1, fc1) = rust_j1_baseline_stream_and_sync(
                wb,
                b_ids,
                b_cmds,
                &cmd_vx,
                &cmd_vy,
                &cmd_vz,
                &mut mirror_base,
                SYNC_ITERS,
            );
            let dt_b = t0.elapsed().as_secs_f64() * 1e6;
            sink ^= c1 ^ c2;
            base_ffi_calls = fc1;
            opt_ffi_calls = fc2;
            (dt_b, dt_o)
        };

        if r >= 0 {
            base_times.push(tb_us);
            opt_times.push(to_us);
        }
    }
    black_box(sink);

    unsafe {
        j1_world_destroy(w_a);
        j1_world_destroy(w_b);
    }

    let med_b = median(base_times);
    let med_o = median(opt_times);
    let cpu_saved = (1.0 - med_o / med_b) * 100.0;
    let ffi_saved = (1.0 - (opt_ffi_calls as f64) / (base_ffi_calls as f64)) * 100.0;

    // Allocated bytes. The candidate keeps the mirror and adds a ring with room for every body.
    let mem_base = (NUM_BODIES * size_of::<J1BodyPoseC>()) as u64;
    let mem_opt = mem_base + ring.allocated_bytes();
    let mem_saved = (1.0 - (mem_opt as f64) / (mem_base as f64)) * 100.0;
    let parity = diff_ok && state_eq && all_asleep;
    let passed = parity && skipped_row_seen && steady_allocs == 0;

    JWorkloadResultC {
        baseline_us: med_b,
        optimized_us: med_o,
        cpu_saved_pct: cpu_saved,
        work_saved_pct: ffi_saved,
        mem_saved_pct: mem_saved,
        baseline_work: base_ffi_calls,
        optimized_work: opt_ffi_calls,
        mem_baseline_bytes: mem_base,
        mem_optimized_bytes: mem_opt,
        steady_allocs,
        arena_hits,
        temp_peak_bytes: temp_peak,
        state_digest: state_hash,
        max_err: if diff_ok && state_eq { 0.0 } else { 1.0 },
        passed: if passed { 1 } else { 0 },
        parity_ok: if parity { 1 } else { 0 },
        neg_control_ok: if skipped_row_seen { 1 } else { 0 },
        reserved_u32: 0,
    }
}

fn combine_digest(mut h: u64, v: u64) -> u64 {
    for b in v.to_le_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(1099511628211u64);
    }
    h
}

struct Row {
    id: &'static str,
    name: &'static str,
    time_metric: &'static str,
    work_metric: &'static str,
    baseline: &'static str,
    r: JWorkloadResultC,
}

fn savings_label(baseline: &str, r: &JWorkloadResultC) -> &'static str {
    let least = r.cpu_saved_pct.min(r.work_saved_pct).min(r.mem_saved_pct);
    if baseline == "synthetic" || baseline == "uncached" {
        "no fair baseline"
    } else if least >= SAVINGS_TARGET_PCT {
        "meets target"
    } else {
        "below target"
    }
}

fn main() {
    let mut json_mode = false;
    let mut verbose = false;
    let mut only: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => json_mode = true,
            "--verbose" => verbose = true,
            "--only" => {
                only = args.next().filter(|id| ["J1", "J2", "J3", "J4", "J5", "J6"].contains(&id.as_str()));
                if only.is_none() {
                    eprintln!("--only needs one of J1 to J6");
                    std::process::exit(2);
                }
            }
            _ => {
                eprintln!("unknown argument {arg:?}; usage: jolt_v2_ffi [--json] [--verbose] [--only J1..J6]");
                std::process::exit(2);
            }
        }
    }
    let runs = |id: &str| only.as_deref().map_or(true, |o| o == id);

    if unsafe { jolt_v2_init_runtime() } == 0 {
        eprintln!("FATAL: VerifyJoltVersionID() failed!");
        std::process::exit(1);
    }

    let note = |what: &str| {
        if verbose {
            eprintln!("[jolt_v2] {what}");
        }
    };
    let mut j2 = J2DetResultC::default();
    let mut j3 = JWorkloadResultC::default();
    let mut j3_split = J3SplitC::default();
    let mut j4 = JWorkloadResultC::default();
    let mut j4_split = J4SplitC::default();
    let mut j5 = JWorkloadResultC::default();
    let mut j6 = J6RollbackResultC::default();
    let mut j1 = JWorkloadResultC::default();
    if runs("J1") {
        note("running J1...");
        j1 = run_j1();
    }
    unsafe {
        if runs("J2") {
            note("running J2...");
            jolt_v2_run_j2(&mut j2);
        }
        if runs("J3") {
            note("running J3...");
            jolt_v2_run_j3(&mut j3, &mut j3_split);
        }
        if runs("J4") {
            note("running J4...");
            jolt_v2_run_j4(&mut j4, &mut j4_split);
        }
        if runs("J5") {
            note("running J5...");
            jolt_v2_run_j5(&mut j5);
        }
        if runs("J6") {
            note("running J6...");
            jolt_v2_run_j6(&mut j6);
        }
        note("done.");
        jolt_v2_shutdown_runtime();
    }

    let row = |id, name, time_metric, work_metric, baseline, r| Row { id, name, time_metric, work_metric, baseline, r };
    let mut rows = vec![
        row("J1", "rust_cpp_ffi_mirror_bulk", "elapsed time, export only", "ffi_crossings", "standard: one locked BodyInterface call per body", j1),
        row("J2", "mt_determinism_bodypair_queue", "elapsed time", "sort_and_merge_ops", "standard: per-worker vectors, one merge, std::sort", j2.base),
        row("J3", "batched_query_window_road", "thread CPU time", "bvh_walks_and_leaf_tests", "standard: locked NarrowPhaseQuery, one broadphase layer", j3),
        row("J4", "character_virtual_2tier_pooled", "thread CPU time", "extended_updates", "synthetic", j4),
        row("J5", "m9_destruction_bs2_swap", "thread CPU time", "shape_elements_written", "standard: full compound and mesh rebuild", j5),
        row("J6", "group_world_and_rollback_equiv", "thread CPU time", "snapshot_bytes", "standard: full SaveState copy", j6.base),
    ];

    rows.retain(|w| runs(w.id));

    let all_passed = rows.iter().all(|w| w.r.passed == 1);
    let total_steady_allocs: u64 = rows.iter().map(|w| w.r.steady_allocs).sum();
    let total_arena_hits: u64 = rows.iter().map(|w| w.r.arena_hits).sum();

    let mut overall_digest = 14695981039346656037u64;
    for w in &rows {
        overall_digest = combine_digest(overall_digest, w.r.state_digest);
    }

    if json_mode {
        println!("{{");
        println!("  \"suite\": \"jolt_v2\",");
        println!("  \"schema_version\": 4,");
        println!("  \"jolt_version\": \"5.7.0\",");
        println!("  \"savings_target_pct\": {SAVINGS_TARGET_PCT:.1},");
        println!("  \"all_passed\": {all_passed},");
        println!("  \"total_steady_allocs\": {total_steady_allocs},");
        println!("  \"total_arena_hits\": {total_arena_hits},");
        println!("  \"overall_state_digest\": \"0x{overall_digest:016x}\",");
        if runs("J2") {
            println!("  \"j2_determinism\": {{");
            println!("    \"ticks_verified\": {},", j2.ticks_verified);
            println!("    \"memcmp_all_zero\": {},", j2.memcmp_all_zero == 1);
            println!("    \"worker_fp_entries\": {},", j2.worker_fp_entries);
            println!("    \"worker_fp_expected\": {},", j2.worker_fp_expected);
            println!("    \"callbacks_wrong_fp_mode\": {},", j2.callbacks_wrong_fp_mode);
            println!("    \"awake_ticks\": {},", j2.awake_ticks);
            println!("    \"large_island_ticks\": {},", j2.large_island_ticks);
            println!("    \"threads_seen_w8\": {},", j2.threads_seen_w8);
            println!("    \"perturbation_seen\": {},", j2.perturbation_seen == 1);
            println!("    \"hash_w1\": \"0x{:016x}\",", j2.hash_w1);
            println!("    \"hash_w2\": \"0x{:016x}\",", j2.hash_w2);
            println!("    \"hash_w3\": \"0x{:016x}\",", j2.hash_w3);
            println!("    \"hash_w4\": \"0x{:016x}\",", j2.hash_w4);
            println!("    \"hash_w8\": \"0x{:016x}\"", j2.hash_w8);
            println!("  }},");
        }
        if runs("J3") {
            println!("  \"j3_errors\": {{");
            println!("    \"against_jolt_m\": {:.6e},", j3_split.baseline_err_m);
            println!("    \"against_f64_formula_m\": {:.6e},", j3_split.formula_err_m);
            println!("    \"control_f32_position_m\": {:.6e},", j3_split.f32_position_err_m);
            println!("    \"formula_wheels\": {},", j3_split.formula_wheels);
            println!("    \"wheels_on_moving_boxes\": {}", j3_split.wheels_on_moving_boxes);
            println!("  }},");
        }
        if runs("J4") {
            println!("  \"j4_split\": {{");
            println!("    \"tier1_us\": {:.3},", j4_split.tier1_us);
            println!("    \"tier2_controller_us\": {:.3},", j4_split.tier2_controller_us);
            println!("    \"tier2_batch_us\": {:.3},", j4_split.tier2_batch_us);
            println!("    \"tier2_fallbacks\": {},", j4_split.tier2_fallbacks);
            println!("    \"contact_budget_bytes_planned\": {},", j4_split.contact_budget_bytes);
            println!("    \"lane_high_water_bytes\": {},", j4_split.lane_high_water_bytes);
            println!("    \"move_scratch_peak_bytes\": {},", j4_split.move_scratch_peak_bytes);
            println!("    \"stick_scratch_peak_bytes\": {},", j4_split.stick_scratch_peak_bytes);
            println!("    \"move_contacts_max\": {},", j4_split.move_contacts_max);
            println!("    \"move_hit_overflows\": {},", j4_split.move_hit_overflows);
            println!("    \"lane_continuation_bytes\": 131072");
            println!("  }},");
        }
        if runs("J6") {
            println!("  \"j6_rollback\": {{");
            println!("    \"group_scratch_peak_bytes\": {},", j6.group_scratch_peak_bytes);
            println!("    \"group_scratch_limit_bytes\": 524288,");
            println!("    \"stock_snapshot_bytes\": {},", j6.stock_snapshot_bytes);
            println!("    \"delta_snapshot_bytes\": {},", j6.delta_snapshot_bytes);
            println!("    \"delta_wakes_bytes\": {},", j6.delta_wakes_bytes);
            println!("    \"pool_bytes\": {},", j6.pool_bytes);
            println!("    \"restore_image_bytes\": {},", j6.restore_image_bytes);
            println!("    \"overlay_bytes\": {},", j6.overlay_bytes);
            println!("    \"restore_m8_us\": {:.3},", j6.restore_m8_us);
            println!("    \"eq_m1_k_k1_k60\": {},", j6.eq_m1_k_k1_k60 == 1);
            println!("    \"eq_m4_k_k1_k60\": {},", j6.eq_m4_k_k1_k60 == 1);
            println!("    \"eq_m8_k_k1_k60\": {},", j6.eq_m8_k_k1_k60 == 1);
            println!("    \"slept_in_window\": {},", j6.slept_in_window == 1);
            println!("    \"eq_24_wakes_a_tick\": {},", j6.eq_wakes == 1);
            println!("    \"delta_over_limit_refused\": {},", j6.limit_kept == 1);
            println!("    \"damaged_record_refused\": {},", j6.damage_refused == 1);
            println!("    \"group_tap_points\": {},", j6.group_tap_points);
            println!("    \"group_tap_limit\": 256,");
            println!("    \"character_contacts_at_k\": {},", j6.contacts_at_k);
            println!("    \"character_records_checked\": {},", j6.character_records);
            println!("    \"character_fields_missing\": {},", j6.character_fields_missing);
            println!("    \"pending_force_refused\": {},", j6.force_refused == 1);
            println!("    \"session_controls_seen\": {},", j6.session_controls.count_ones());
            println!("    \"session_controls\": {},", J6_SESSION_CONTROLS.count_ones());
            println!("    \"scenes\": [");
            for (i, (name, s)) in J6_SCENES.iter().zip(&j6.scenes).enumerate() {
                println!("      {{ \"name\": \"{name}\", \"ticks\": {}, \"frames\": {}, \"awake_max\": {}, \"pairs_max\": {}, \"points\": {}, \"ticks_between_points_max\": {},", s.ticks, s.frames, s.awake_max, s.pairs_max, s.points, s.gap_max);
                println!("        \"delta_min\": {}, \"delta_p50\": {}, \"delta_p95\": {}, \"delta_max\": {}, \"pool_high\": {}, \"image_high\": {}, \"overlay_high\": {},", s.delta_min, s.delta_p50, s.delta_p95, s.delta_max, s.pool_high, s.image_high, s.overlay_high);
                println!("        \"late_frames\": {}, \"unpredicted_frames\": {}, \"steps_max\": {}, \"back_past_confirmed_max\": {}, \"exact\": {} }}{}", s.late_frames, s.unpredicted_frames, s.steps_max, s.back_past_confirmed_max, s.exact == 1, if i + 1 < J6_SCENES.len() { "," } else { "" });
            }
            println!("    ]");
            println!("  }},");
        }
        println!("  \"workloads\": [");
        for (i, w) in rows.iter().enumerate() {
            let r = &w.r;
            println!("    {{");
            println!("      \"id\": \"{}\", \"name\": \"{}\",", w.id, w.name);
            println!("      \"baseline\": \"{}\", \"savings\": \"{}\",", w.baseline, savings_label(w.baseline, r));
            println!("      \"time_metric\": \"{}\", \"baseline_us\": {:.3}, \"optimized_us\": {:.3}, \"cpu_saved_pct\": {:.2},", w.time_metric, r.baseline_us, r.optimized_us, r.cpu_saved_pct);
            println!("      \"work_metric\": \"{}\", \"baseline_work\": {}, \"optimized_work\": {}, \"work_saved_pct\": {:.2},", w.work_metric, r.baseline_work, r.optimized_work, r.work_saved_pct);
            println!("      \"mem_baseline_bytes\": {}, \"mem_optimized_bytes\": {}, \"mem_saved_pct\": {:.2},", r.mem_baseline_bytes, r.mem_optimized_bytes, r.mem_saved_pct);
            println!("      \"steady_allocs\": {}, \"arena_hits\": {}, \"temp_peak_bytes\": {},", r.steady_allocs, r.arena_hits, r.temp_peak_bytes);
            // JSON has no infinity; a failed comparison is reported as null.
            let max_err = if r.max_err.is_finite() { format!("{:.6e}", r.max_err) } else { "null".to_string() };
            println!("      \"max_err\": {}, \"parity_ok\": {}, \"neg_control_ok\": {},", max_err, r.parity_ok == 1, r.neg_control_ok == 1);
            println!("      \"digest\": \"0x{:016x}\", \"passed\": {}", r.state_digest, r.passed == 1);
            println!("    }}{}", if i + 1 < rows.len() { "," } else { "" });
        }
        println!("  ]");
        println!("}}");
    } else {
        println!("Sapphire M7 Jolt 5.7.0 v2 Benchmark & Determinism Suite");
        println!("{:-<118}", "");
        println!(
            "{:<4} {:<32} {:>10} {:>10} {:>8} {:>9} {:>9} {:>17} {:>6}",
            "ID", "Workload", "Base(us)", "Opt(us)", "Time%", "Work%", "Mem%", "Savings", "Pass"
        );
        for w in &rows {
            let r = &w.r;
            println!(
                "{:<4} {:<32} {:>10.2} {:>10.2} {:>7.2}% {:>8.2}% {:>8.2}% {:>17} {:>6}",
                w.id,
                w.name,
                r.baseline_us,
                r.optimized_us,
                r.cpu_saved_pct,
                r.work_saved_pct,
                r.mem_saved_pct,
                savings_label(w.baseline, r),
                if r.passed == 1 { "PASS" } else { "FAIL" }
            );
            println!("     {}; against {}", w.time_metric, w.baseline);
            println!("     {} backing heap allocations, {} served from the arena", r.steady_allocs, r.arena_hits);
        }
        println!("{:-<118}", "");
        if runs("J2") {
            println!(
                "J2 W={{1,2,3,4,8}} {}t memcmp==0: {} (hash=0x{:016x}), {}/{} pool threads entered the D7 FP mode, {} callbacks outside it",
                j2.ticks_verified,
                j2.memcmp_all_zero == 1,
                j2.hash_w1,
                j2.worker_fp_entries,
                j2.worker_fp_expected,
                j2.callbacks_wrong_fp_mode
            );
            println!(
                "J2 {} awake ticks, {} with an island of 128 or more contacts, callbacks on {} threads at W=8, one-bit change seen: {}",
                j2.awake_ticks, j2.large_island_ticks, j2.threads_seen_w8, j2.perturbation_seen == 1
            );
        }
        if runs("J3") {
            println!(
                "J3 at 45 km: {:.3e} m from Jolt, {:.3e} m from the f64 formula over {} wheels; control with f32 positions {:.3e} m",
                j3_split.baseline_err_m, j3_split.formula_err_m, j3_split.formula_wheels, j3_split.f32_position_err_m
            );
        }
        if runs("J4") {
            println!(
                "J4 is a smaller simulation: 32 movers {:.2} us in both arms; the other 96: controller {:.2} us, support planes {:.2} us, {} fallbacks",
                j4_split.tier1_us, j4_split.tier2_controller_us, j4_split.tier2_batch_us, j4_split.tier2_fallbacks
            );
            println!(
                "J4 one move onto a finely cut step: {} B of scratch ({} B for a drop onto a funnel), {} contacts, {} moves over 255 hits; lane mark {} of 131072 B",
                j4_split.move_scratch_peak_bytes, j4_split.stick_scratch_peak_bytes, j4_split.move_contacts_max, j4_split.move_hit_overflows, j4_split.lane_high_water_bytes
            );
        }
        if runs("J6") {
            println!(
                "J6 GroupScratch peak={} B (<=524288 B) | full state={} B -> largest delta={} B | D-03 M={{1,4,8}}: {}/{}/{}",
                j6.group_scratch_peak_bytes,
                j6.stock_snapshot_bytes,
                j6.delta_snapshot_bytes,
                j6.eq_m1_k_k1_k60 == 1,
                j6.eq_m4_k_k1_k60 == 1,
                j6.eq_m8_k_k1_k60 == 1
            );
            println!(
                "J6 eight ticks in use: pool {} B + image {} B + overlay {} B; 24 wakes a tick exact={} with deltas up to {} B; {} character contacts at K; {} of {} session controls seen",
                j6.pool_bytes, j6.restore_image_bytes, j6.overlay_bytes, j6.eq_wakes == 1, j6.delta_wakes_bytes, j6.contacts_at_k, j6.session_controls.count_ones(), J6_SESSION_CONTROLS.count_ones()
            );
            println!(
                "J6 {} character records equal the controller and a restored twin; saved fields that never changed: {:#x}; pending force refused: {}",
                j6.character_records, j6.character_fields_missing, j6.force_refused == 1
            );
            for (name, s) in J6_SCENES.iter().zip(&j6.scenes) {
                println!(
                    "J6 {name}: exact {}, {} ticks, awake {}, pairs {}; delta min/p50/p95/max {}/{}/{}/{} B, points up to {} apart; pool {} B, image {} B, overlay {} B; late {} and unpredicted {} of {} frames",
                    s.exact == 1, s.ticks, s.awake_max, s.pairs_max, s.delta_min, s.delta_p50, s.delta_p95, s.delta_max, s.gap_max, s.pool_high, s.image_high, s.overlay_high, s.late_frames, s.unpredicted_frames, s.frames
                );
            }
        }
    }

    if !all_passed {
        std::process::exit(1);
    }
}
