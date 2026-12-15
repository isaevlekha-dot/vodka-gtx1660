//! Opt-in ordered intervals for exact title-frame tail measurements.
//! Reuses Meter's existing buffer. No per-frame event, file IO or GPU work is added.
use std::fmt;
use std::time::{Instant, SystemTime};

pub(super) struct FrameIntervalTrace {
    mono: Instant,
    unix_us: u64,
    sample_count: u64,
}

pub(super) struct Batch<'a> {
    pub(super) end_seq: u64,
    pub(super) end_unix_us: u64,
    pub(super) values_us: Ordered<'a>,
}

pub(super) struct Ordered<'a>(&'a [u32]);

impl fmt::Display for Ordered<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, interval) in self.0.iter().enumerate() {
            if i != 0 {
                f.write_str(",")?;
            }
            write!(f, "{interval}")?;
        }
        Ok(())
    }
}

impl FrameIntervalTrace {
    pub(super) fn from_env(anchor: Instant) -> Option<Self> {
        if std::env::var("LARP_TRACE_TITLE_INTERVALS").as_deref() != Ok("1") {
            return None;
        }
        Self::new(anchor, SystemTime::now())
    }

    fn new(mono: Instant, wall: SystemTime) -> Option<Self> {
        let unix_us = wall.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_micros().try_into().ok()?;
        Some(Self { mono, unix_us, sample_count: 0 })
    }

    pub(super) fn batch<'a>(&mut self, end: Instant, intervals: &'a [u32]) -> Option<Batch<'a>> {
        if intervals.is_empty() {
            return None;
        }
        let elapsed_us: u64 = end.checked_duration_since(self.mono)?.as_micros().try_into().ok()?;
        let end_unix_us = self.unix_us.checked_add(elapsed_us)?;
        self.sample_count = self.sample_count.checked_add(intervals.len().try_into().ok()?)?;
        Some(Batch {
            end_seq: self.sample_count,
            end_unix_us,
            values_us: Ordered(intervals),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn ordered_batches_preserve_ticks_and_skip_empty_reports() {
        let now = Instant::now();
        let wall = SystemTime::UNIX_EPOCH + Duration::from_secs(10);
        let mut trace = FrameIntervalTrace::new(now, wall).unwrap();
        assert!(trace.batch(now, &[]).is_none());
        let first = trace.batch(now + Duration::from_millis(47), &[21_000, 7_000, 19_000]).unwrap();
        assert_eq!(first.values_us.to_string(), "21000,7000,19000");
        assert_eq!((first.end_seq, first.end_unix_us), (3, 10_047_000));
        let next = trace.batch(now + Duration::from_micros(80_001), &[33_001]).unwrap();
        assert_eq!(next.values_us.to_string(), "33001");
        assert_eq!((next.end_seq, next.end_unix_us), (4, 10_080_001));
    }

    #[test]
    fn disabled_path_returns_no_trace_with_env_unset() {
        // Don't mutate the shared process environment in a test.
        if std::env::var("LARP_TRACE_TITLE_INTERVALS").as_deref() != Ok("1") {
            assert!(FrameIntervalTrace::from_env(Instant::now()).is_none());
        }
    }
}
