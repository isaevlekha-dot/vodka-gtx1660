//! Recognize the lighting fallback shaders without decoding the container.
//! Called as unique compute shaders are interned under the shared shader-map lock.
use memchr::memmem;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Role {
    Resolve,
    Radiance,
    Miss,
}

pub(crate) fn role(container: &[u8]) -> Option<Role> {
    let mut best = None;
    // All three signatures start with CS_. A single vectorized search replaces
    // three scalar passes over mostly unrelated binary data. The priority is
    // unchanged even if one buffer contains several matching names.
    for at in memmem::find_iter(container, b"CS_") {
        let tail = &container[at + 3..];
        if tail.starts_with(b"ScreenProbes_TemporalResolve") {
            return Some(Role::Resolve);
        }
        if tail.starts_with(b"CacheScreenSpaceRadiance") {
            best = Some(Role::Radiance);
        } else if best.is_none()
            && let Some(rest) = tail.strip_prefix(b"RayMiss_")
            && rest.get(8) == Some(&b'_')
            && rest[..8].iter().all(u8::is_ascii_hexdigit)
        {
            best = Some(Role::Miss);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn role_at_zero_end_and_every_truncation_boundary() {
        let hits: [(&[u8], Role); 3] = [
            (b"CS_ScreenProbes_TemporalResolve", Role::Resolve),
            (b"CS_CacheScreenSpaceRadiance", Role::Radiance),
            (b"CS_RayMiss_1A2b3c4D_", Role::Miss),
        ];
        for (needle, want) in hits {
            assert_eq!(role(needle), Some(want));
            for prefix_len in 0..needle.len() {
                assert_eq!(role(&needle[..prefix_len]), None);
            }
            let mut at_end = vec![0xff; 8191];
            at_end.extend_from_slice(needle);
            assert_eq!(role(&at_end), Some(want));
        }
        for bad in [
            b"CS_RayMiss_123z5678_" as &[u8],
            b"CS_RayMiss_Volumetrics_",
            b"_CS_RayMiss_123456789_",
        ] {
            assert_eq!(role(bad), None);
        }
    }
    #[test]
    fn priority_not_first_seen() {
        let miss = &b"CS_RayMiss_aBcD1234_"[..];
        let radiance = &b"CS_CacheScreenSpaceRadiance"[..];
        let resolve = &b"CS_ScreenProbes_TemporalResolve"[..];
        for pair in [[miss, radiance], [radiance, miss]] {
            assert_eq!(role(&pair.concat()), Some(Role::Radiance));
        }
        for seq in [
            [resolve, miss, radiance],
            [radiance, miss, resolve],
            [miss, resolve, radiance],
        ] {
            assert_eq!(role(&seq.concat()), Some(Role::Resolve));
        }
    }
}
