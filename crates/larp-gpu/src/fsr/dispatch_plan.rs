//! An FSR dispatch always has exactly seven resource slots. The fixed
//! plan avoids per-frame heap lists without changing host-side preparation.
pub(super) const SLOTS: usize = 7;

pub(super) fn make(
    stated: [u32; SLOTS],
    mut has_host: impl FnMut(usize) -> bool,
    needs: impl Fn(usize) -> u32,
    legacy: impl Fn(u32) -> u32,
) -> [Option<(u32, u32)>; SLOTS] {
    core::array::from_fn(|i| {
        // Checking for a host resource can make it resident. Keep the
        // original probe order, including slots already in the desired state.
        (has_host(i) && stated[i] & needs(i) == 0).then(|| (legacy(stated[i]), legacy(needs(i))))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same_transitions_and_probe_order_as_original_for_all_slot_masks() {
        let need = |i| if i == SLOTS - 1 { 4 } else { 2 };
        let legacy = |s| s << 3;
        for present in 0u32..(1 << SLOTS) {
            for correct in 0u32..(1 << SLOTS) {
                let stated = core::array::from_fn(|i| {
                    if correct & (1 << i) != 0 {
                        need(i) | 1
                    } else {
                        1
                    }
                });
                let host = |i: usize| present & (1u32 << i) != 0;
                let reference: Vec<_> = (0..SLOTS)
                    .filter(|&i| host(i))
                    .filter(|&i| stated[i] & need(i) == 0)
                    .map(|i| (i, legacy(stated[i]), legacy(need(i))))
                    .collect();
                let mut visits = 0;
                let planned = make(
                    stated,
                    |i| {
                        assert_eq!(visits, i);
                        visits += 1;
                        host(i)
                    },
                    need,
                    legacy,
                );
                assert_eq!(visits, SLOTS);
                let got: Vec<_> = planned
                    .iter()
                    .enumerate()
                    .filter_map(|(i, x)| x.map(|(a, b)| (i, a, b)))
                    .collect();
                assert_eq!(got, reference);
            }
        }
    }
}
