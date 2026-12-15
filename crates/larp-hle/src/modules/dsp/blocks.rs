//! Bounded scratch buffers and diagnostics for async convolution.
//! No mutex, heap allocation or log formatting is needed simply to report
//! pressure on the submitting mixer. PCM buffers belong to the caller
//! until their corresponding job completes.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub(super) const SLOTS: usize = 2;

#[derive(Default)]
pub(super) struct Inputs([Option<Vec<f32>>; SLOTS]);

impl Inputs {
    pub(super) fn new(samples: usize) -> Self {
        Self(core::array::from_fn(|_| Some(Vec::with_capacity(samples))))
    }

    pub(super) fn take(&mut self) -> Vec<f32> {
        self.0.iter_mut().find_map(Option::take).unwrap_or_default()
    }

    pub(super) fn give_back(&mut self, completed: Option<Vec<f32>>) {
        if let Some(input) = completed
            && let Some(place) = self.0.iter_mut().find(|item| item.is_none())
        {
            *place = Some(input);
        }
    }
}

#[derive(Default)]
pub(super) struct Pressure {
    overlaps: AtomicU64,
    // Pair the count with the max wait so a reporter cannot split one
    // event across windows. Only the uncommon backpressure path updates it.
    waits: AtomicU64,
}

impl Pressure {
    pub(super) const fn new() -> Self {
        Self {
            overlaps: AtomicU64::new(0),
            waits: AtomicU64::new(0),
        }
    }

    pub(super) fn record(&self, overlapping: bool, waited_us: Option<u64>) {
        if overlapping {
            self.overlaps.fetch_add(1, Relaxed);
        }
        if let Some(us) = waited_us {
            let us = us.min(u32::MAX as u64);
            let _ = self.waits.fetch_update(Relaxed, Relaxed, |prev| {
                let count = ((prev >> 32) as u32).saturating_add(1);
                Some((u64::from(count) << 32) | us.max(prev & u64::from(u32::MAX)))
            });
        }
    }

    pub(super) fn take(&self) -> (u64, u32, u32) {
        let waits = self.waits.swap(0, Relaxed);
        (
            self.overlaps.swap(0, Relaxed),
            (waits >> 32) as u32,
            waits as u32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_in_flight_inputs_keep_their_allocations_across_bursts() {
        let mut pool = Inputs::new(1024);
        let mut a = pool.take();
        let mut b = pool.take();
        let mut original = [a.as_ptr() as usize, b.as_ptr() as usize];
        original.sort_unstable();
        assert_ne!(original[0], original[1]);
        a.extend_from_slice(&[1.25; 1024]);
        b.extend_from_slice(&[-1.0; 1024]);
        pool.give_back(Some(b));
        pool.give_back(None);
        pool.give_back(Some(a));
        for _ in 0..64 {
            let mut a = pool.take();
            let mut b = pool.take();
            let mut both = [a.as_ptr() as usize, b.as_ptr() as usize];
            both.sort_unstable();
            assert_eq!(both, original);
            for block in [&mut a, &mut b] {
                assert!(block.capacity() >= 1024);
                block.clear();
                block.extend_from_slice(&[0.5; 1024]);
            }
            pool.give_back(Some(a));
            pool.give_back(Some(b));
        }
    }

    #[test]
    fn pressure_counts_real_waits_separately_from_normal_overlap() {
        let p = Pressure::new();
        p.record(false, None);
        p.record(true, None);
        p.record(false, Some(1000));
        p.record(true, Some(9800));
        p.record(false, Some(300));
        assert_eq!(p.take(), (2, 3, 9800));
        assert_eq!(p.take(), (0, 0, 0));
        p.record(false, Some(u64::MAX));
        assert_eq!(p.take(), (0, 1, u32::MAX));
    }
}
