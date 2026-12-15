//! Only immutable shader layout belongs here. Values, descriptor versions, heap
//! serials, UAV hazards and resource lifetimes are still resolved at draw time.

pub(crate) const MAX_TABLES: usize = 4;
pub(crate) const MAX_ARGS: usize = 24;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct BindNeeds(u8);

impl BindNeeds {
    const LISTS: u8 = 1;
    const SRVS: u8 = 2;
    const VIEWS: u8 = 4;
    const CBVS: u8 = 8;

    #[inline]
    pub(crate) fn merge(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    #[inline]
    pub(crate) fn heap(self) -> bool {
        self.0 & (Self::LISTS | Self::VIEWS) != 0
    }
    #[inline]
    pub(crate) fn epochs(self) -> bool {
        self.0 != 0
    }
    #[inline]
    pub(crate) fn srv_cache(self) -> bool {
        self.0 & Self::SRVS != 0
    }
    #[inline]
    pub(crate) fn cbv_cache(self) -> bool {
        self.0 & (Self::CBVS | Self::SRVS) != 0
    }
    #[inline]
    pub(crate) fn views(self) -> bool {
        self.0 & Self::VIEWS != 0
    }
}

/// Ordered distinct source slots for a *candidate* cache entry. A miss still
/// snapshots the live tables; no address, version or snapshot is cached here.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BindShape {
    pub(crate) needs: BindNeeds,
    slots: [u8; MAX_TABLES],
    count: u8,
}
impl BindShape {
    pub(crate) const EMPTY: Self = Self {
        needs: BindNeeds(0),
        slots: [0; MAX_TABLES],
        count: u8::MAX,
    };

    pub(crate) fn new(
        lists: bool,
        srvs: usize,
        table_srvs: usize,
        bundle: bool,
        uavs: bool,
        cbvs: usize,
        slots: impl IntoIterator<Item = u8>,
    ) -> Self {
        let views = table_srvs != 0 || bundle || uavs;
        let mut s = Self {
            needs: BindNeeds(
                (lists as u8) * BindNeeds::LISTS
                    | ((srvs != 0) as u8) * BindNeeds::SRVS
                    | (views as u8) * BindNeeds::VIEWS
                    | ((cbvs != 0) as u8) * BindNeeds::CBVS,
            ),
            ..Self::EMPTY
        };
        let size = srvs + table_srvs + usize::from(bundle) + cbvs;
        if uavs || size == 0 || size > MAX_ARGS {
            return s;
        }
        let mut n = 0;
        for slot in slots {
            if s.slots[..n].contains(&slot) {
                continue;
            }
            if n == MAX_TABLES {
                return s;
            } // can't ever cache this layout
            s.slots[n] = slot;
            n += 1;
        }
        s.count = n as u8;
        s
    }
    #[inline]
    pub(crate) fn cache_slots(&self) -> Option<&[u8]> {
        self.slots.get(..usize::from(self.count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_slots_are_distinct_in_first_encounter_order() {
        let s = BindShape::new(false, 2, 1, true, false, 1, [3, 1, 3, 7, 1, 0, 3]);
        assert_eq!(s.cache_slots(), Some(&[3, 1, 7, 0][..]));
        assert!(s.needs.views() && s.needs.heap() && s.needs.srv_cache() && s.needs.cbv_cache());
        for s in [
            BindShape::new(false, 0, 0, true, false, 0, [1, 5, 7, 8, 11]),
            BindShape::new(false, 1, 0, false, true, 0, [0]),
            BindShape::new(false, MAX_ARGS + 1, 0, false, false, 0, [0]),
            BindShape::new(false, 0, 0, false, false, 0, []),
        ] {
            assert!(s.cache_slots().is_none());
        }
        assert!(
            BindShape::new(false, MAX_ARGS, 0, false, false, 0, [0])
                .cache_slots()
                .is_some()
        );
    }
    #[test]
    fn all_immutable_flags_match_direct_reference() {
        for a in 0..64u8 {
            for b in 0..64u8 {
                let mut aggregate = BindNeeds::default();
                let mut expected = (false, false, false, false, false);
                for mask in [a, b] {
                    let [ls, srv, ts, bun, uav, cbv] = [1, 2, 4, 8, 16, 32].map(|m| mask & m != 0);
                    let view = ts || bun || uav;
                    let n =
                        BindShape::new(ls, srv as usize, ts as usize, bun, uav, cbv as usize, [7])
                            .needs;
                    aggregate = aggregate.merge(n);
                    expected.0 |= ls || view;
                    expected.1 |= ls || view || srv || cbv;
                    expected.2 |= srv;
                    expected.3 |= cbv || srv;
                    expected.4 |= view;
                }
                assert_eq!(
                    (
                        aggregate.heap(),
                        aggregate.epochs(),
                        aggregate.srv_cache(),
                        aggregate.cbv_cache(),
                        aggregate.views()
                    ),
                    expected
                );
            }
        }
    }
}
