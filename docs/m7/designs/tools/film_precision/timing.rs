//! Optional small dispatch timings. Measure the same mixed-mode diagnostic
//! pipeline on hot data. The bracket excludes submit, readback and CPU waits.
use super::{B, Mode, Probe, TX, TY, w};
const RUNS: usize = 12;
const REPEAT: usize = 16;

pub fn measure(gpu: &Probe) {
    let stamp = gpu.d.create_query_set(&w::QuerySetDescriptor {
        label: None,
        ty: w::QueryType::Timestamp,
        count: 2,
    });
    let resolved = gpu.d.create_buffer(&w::BufferDescriptor {
        label: None,
        size: 16,
        usage: B::QUERY_RESOLVE | B::COPY_SRC,
        mapped_at_creation: false,
    });
    let period = gpu.q.get_timestamp_period() as f64;
    assert!(period > 0. && period.is_finite());
    println!("GPU timestamp period {period} ns, {RUNS} passes per mode, {REPEAT} dispatches/pass");
    for n in [1, 3, 8, 15, 16] {
        let modes = [
            Mode::Native,
            Mode::Divide,
            Mode::Product,
            Mode::Pair,
            Mode::PairProduct,
            Mode::PairProduct,
        ];
        let mut times = [[0.; RUNS]; 6];
        // Rotate native, integer finish, pair, and pair with exact masks.
        for round in 0..RUNS + 1 {
            for i in 0..modes.len() {
                let k = (i + round) % modes.len();
                let mode = modes[k];
                gpu.q
                    .write_buffer(&gpu.params, 0, &mode.params(0, n, k != 5));
                let mut encoder = gpu.d.create_command_encoder(&Default::default());
                {
                    let mut pass = encoder.begin_compute_pass(&w::ComputePassDescriptor {
                        label: None,
                        timestamp_writes: Some(w::ComputePassTimestampWrites {
                            query_set: &stamp,
                            beginning_of_pass_write_index: Some(0),
                            end_of_pass_write_index: Some(1),
                        }),
                    });
                    pass.set_pipeline(&gpu.pipeline);
                    pass.set_bind_group(0, &gpu.group, &[]);
                    for _ in 0..REPEAT {
                        pass.dispatch_workgroups(TX as u32, TY as u32, 1);
                    }
                }
                gpu.q.submit([encoder.finish()]);
                // Same-submission resolve returned all-zero timestamps on M5.
                // Fence before resolving the two counter samples.
                gpu.d
                    .poll(w::PollType::Wait {
                        submission_index: None,
                        timeout: Some(super::TIMEOUT),
                    })
                    .unwrap();
                let mut encoder = gpu.d.create_command_encoder(&Default::default());
                encoder.resolve_query_set(&stamp, 0..2, &resolved, 0);
                encoder.copy_buffer_to_buffer(&resolved, 0, &gpu.readback, 0, 16);
                gpu.q.submit([encoder.finish()]);
                let data = gpu.readback();
                let tick = |i: usize| u64::from(data[i]) | (u64::from(data[i + 1]) << 32);
                let dt = tick(2).checked_sub(tick(0)).expect("timestamp order");
                assert!(
                    tick(0) > 0 && dt > 0 && tick(2) != u64::MAX,
                    "cycles={:?}",
                    &data[..4]
                );
                if round > 0 {
                    times[k][round - 1] = dt as f64 * period / (1000. * REPEAT as f64);
                }
            }
        }
        for (mode, mut samples) in [
            "native",
            "divide",
            "product",
            "pair",
            "pair-product",
            "pair-product-runs",
        ]
        .into_iter()
        .zip(times)
        {
            samples.sort_by(f64::total_cmp);
            let median = (samples[RUNS / 2 - 1] + samples[RUNS / 2]) / 2.;
            println!(
                "timing n={n} {mode} us/dispatch median {median:.3} min {:.3} max {:.3}",
                samples[0],
                samples[RUNS - 1]
            );
        }
    }
}
