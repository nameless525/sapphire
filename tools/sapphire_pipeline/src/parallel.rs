//! Run independent work on a bounded number of threads and collect in input order.

/// `f` over `0..count` on up to `threads` threads, in index order whatever their number.
pub(crate) fn parallel_map<T: Send>(threads: usize, count: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    if threads <= 1 || count <= 1 {
        return (0..count).map(f).collect();
    }
    // Jobs can vary widely in cost. Divide each worker's share into smaller runs so a free
    // worker can take another, still in output order.
    let share = count.div_ceil(threads);
    let chunk = share.div_ceil(16);
    let mut out: Vec<Option<T>> = (0..count).map(|_| None).collect();
    let runs = std::sync::Mutex::new(out.chunks_mut(chunk).enumerate());
    // Release the lock before calling `f`. Each run owns disjoint output slots.
    let next = || runs.lock().expect("only advances the chunk iterator").next();
    // Use the calling thread for one share.
    std::thread::scope(|scope| {
        let run = || {
            while let Some((part, slots)) = next() {
                for (offset, slot) in slots.iter_mut().enumerate() {
                    *slot = Some(f(part * chunk + offset));
                }
            }
        };
        for _ in 1..count.div_ceil(share) {
            scope.spawn(run);
        }
        run();
    });
    out.into_iter().map(|value| value.expect("every slot was filled")).collect()
}
