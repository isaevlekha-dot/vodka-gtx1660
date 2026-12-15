//! Temporal history belongs to a single XeSS context. Only a successful
//! execute makes the latest frame available to the next one.
#[derive(Default)]
pub(super) struct History {
    valid: bool,
}
impl History {
    pub(super) fn reset_for(&self, title_reset: bool) -> bool {
        title_reset || !self.valid
    }
    pub(super) fn finished(&mut self, success: bool) {
        self.valid = success;
    }
}

#[cfg(test)]
mod tests {
    use super::History;

    #[test]
    fn first_frame_gap_failed_execution_and_reset_retry() {
        let mut a = History::default();
        let mut b = History::default();
        assert!(a.reset_for(false));
        a.finished(true);
        b.finished(true);
        assert!(!a.reset_for(false));
        a.finished(false); // skipped or failed
        assert!(a.reset_for(false));
        assert!(!b.reset_for(false));
        a.finished(false);
        assert!(a.reset_for(false));
        a.finished(true);
        assert!(!a.reset_for(false));
        assert!(a.reset_for(true));
        a.finished(false);
        assert!(a.reset_for(false));
        a.finished(true);
        assert!(!a.reset_for(false));
    }
}
