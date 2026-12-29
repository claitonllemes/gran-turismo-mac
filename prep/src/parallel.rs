//! A map over a slice on every core, for the parts of the preparation that are many independent
//! pieces of work (the glyphs of the sharp fonts, #402). The results come back in the slice's order,
//! so what is summed or written from them is the same as on one thread.

use std::sync::atomic::{AtomicUsize, Ordering};

/// `f` of each item, in order. A panic in `f` goes on in the caller.
pub fn map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(items.len());
    if threads < 2 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(at) else {
                return done;
            };
            done.push((at, f(item)));
        }
    };
    let mut results: Vec<(usize, R)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        workers
            .into_iter()
            .flat_map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    results.sort_unstable_by_key(|(at, _)| *at);
    results.into_iter().map(|(_, result)| result).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn results_keep_the_order() {
        let items: Vec<u64> = (0..1000).collect();
        let slow_start = |&n: &u64| {
            if n < 4 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            n * n
        };
        let expected: Vec<u64> = items.iter().map(|n| n * n).collect();
        assert_eq!(super::map(&items, slow_start), expected);
        assert!(super::map(&[] as &[u64], |n| *n).is_empty());
    }
}
