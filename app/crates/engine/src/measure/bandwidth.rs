//! The bandwidth of the computer's memory, without a model: every core reads its own slice of one buffer much larger than the
//! caches, as the engine reads the weights of a model to write a token. The number is the GiB the cores read each second, the
//! median of a few passes.

use engine_cfg::measure::{Bandwidth, Rate, REPEATS};
use std::time::Instant;

/// The buffer the cores read, in bytes: more than any processor's last-level cache, so that what is read comes from the memory.
pub const BUFFER: usize = 1 << 30;

/// Reads `buffer` bytes with all the cores `REPEATS` times. `cancelled` is looked at between the slices read: `None` if it says so.
pub fn measure(buffer: usize, cancelled: &dyn Fn() -> bool) -> Option<Bandwidth> {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let data = vec![1u8; buffer.max(threads * 4096)];
    let slice = data.len() / threads;
    // the pages are in memory from the writing above; one read warms the page tables and the clock of the cores
    let read = |slices: &[&[u8]]| {
        std::thread::scope(|s| {
            let sums: Vec<_> = slices.iter().map(|part| s.spawn(move || part.chunks(4096).map(|c| c.iter().step_by(64).map(|b| u64::from(*b)).sum::<u64>()).sum::<u64>())).collect();
            sums.into_iter().map(|h| h.join().unwrap_or(0)).sum::<u64>()
        })
    };
    let parts: Vec<&[u8]> = data.chunks(slice).take(threads).collect();
    std::hint::black_box(read(&parts));
    let mut rates = Vec::new();
    for _ in 0..REPEATS {
        if cancelled() {
            return None;
        }
        let started = Instant::now();
        std::hint::black_box(read(&parts));
        // one byte in 64 is touched, so a cache line is read for each: the whole buffer crosses the memory bus
        rates.push((parts.iter().map(|p| p.len()).sum::<usize>() as f64 / (1u64 << 30) as f64) / started.elapsed().as_secs_f64());
    }
    let rate = Rate::of(&rates)?;
    Some(Bandwidth { gib_s: rate.per_s, spread: rate.spread })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_buffer_is_read_and_a_cancel_stops_it() {
        let b = measure(64 << 20, &|| false).expect("a number");
        assert!(b.gib_s > 0.1 && b.gib_s.is_finite() && b.spread >= 0.0, "{b:?}");
        assert!(measure(64 << 20, &|| true).is_none());
    }
}
