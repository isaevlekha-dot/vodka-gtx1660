//! A stand-in for the indirect light the title traces rays for, on a card
//! without host ray queries (below ray-tracing tier 1.1, `crate::rt`).
//!
//! There the title's rays find nothing: no structures are built. Its program
//! that resolves the diffuse light of its screen probes
//! (`CS_ScreenProbes_TemporalResolve_*`) then leaves the sky's light
//! outdoors, nothing indoors (walls are black where no lamp or sun reaches)
//! and, in blocks of the picture's tiles, what the probes' memory held. Right
//! after that program the light is raised to an estimate and bounded by a
//! multiple of it.
//!
//! Ported from Victory (crates/victory-gpu/src/ambient.rs, the GTX 1660
//! fork's diffuse part, GPL-3.0-or-later). That a stand-in can be put there,
//! and the shade in creases, are beloooo's find (VIctory-Belobug-AMD,
//! 06031237, 4f45ab88, cd9f78ce), which puts a constant there. The estimate
//! is worked out from the frame instead, so it follows the hour, the room and
//! its lamps: the light the visible surfaces send out (the title keeps it for
//! its own screen traces: `CS_CacheScreenSpaceRadiance`, the frame before) is
//! averaged in 64x36 cells, and every point gets the mean of the cells
//! weighted by the share of its surroundings they cover, as a directional
//! value (first-order harmonics at 160x90 points, taken between them by
//! depth). What it assumes: what is not on screen sends out what is (with a
//! slow mean, so that turning into a dark corner is not black at once). No
//! occlusion but the creases'.
//!
//! Reflections are traced too, at half the picture's size: rays the title's
//! screen-space march resolves take the light seen on screen; the others
//! find nothing, and `CS_RayMiss_*` gives each the sky's light (indoors 10 to
//! 30 times the room's: floors, eyes and glass shine). Right after that
//! program the same estimate, taken along the reflected direction, is put
//! in its place ([`Role::Miss`]); the screen-space resolve that comes next
//! still writes what it found over it.
//!
//! `LARP_AMBIENT`:
//! - unset: the estimate at [`SHARE`] (the share tested on a GTX 1660 SUPER).
//! - `0`/`off`: the title's own output.
//! - a number: that share of the estimate (1: all of it).
//! - `constant:<level>`: the same light everywhere, as beloooo's fork has it.
//!
//! `LARP_AMBIENT_SHADE=<strength>,<radius in metres>` sets the creases.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use crate::host::{HostList, host};

#[path = "ambient_roles.rs"]
mod roles;
pub(crate) use roles::{role, Role};

/// Where the resolve writes the diffuse light (R9G9B9E5 as 32-bit integers)
/// and reads the scene's depth, and where the other writes the light of
/// visible surfaces: root parameter and place in its table, in dwords (as
/// Victory found them; other places are searched by format and size).
pub(crate) const LIGHT: (u8, u32) = (1, 176);
pub(crate) const DEPTH: (u8, u32) = (0, 464);
pub(crate) const RADIANCE: (u8, u32) = (1, 16);
/// The images' formats: R32_UINT holding R9G9B9E5, R11G11B10_FLOAT.
pub(crate) const LIGHT_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R32_UINT;
pub(crate) const RADIANCE_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R11G11B10_FLOAT;
/// Where the miss program writes the reflected light (R11G11B10, half the
/// picture's size) and reads the depth it is given (32-bit, the picture's
/// size).
pub(crate) const MISS_LIGHT: (u8, u32) = (1, 104);
pub(crate) const MISS_DEPTH: (u8, u32) = (0, 1000);
/// The miss program's first root constant: which surfaces its rays are of.
/// Water's are left as they are (the depth there is of what lies under it).
pub(crate) const MISS_OPAQUE: u32 = 0;
pub(crate) const MISS_ALPHA: u32 = 1;
/// The share of the estimate reflections take (Victory's
/// `VICTORY_AMBIENT_SPECULAR=1`, none of the title's sky kept).
const REFLECTED: f32 = 1.0;

/// Policy for synthetic off-screen misses; neither diffuse GI nor hits from
/// the title's screen-space reflection resolve depend on this choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReflectionMiss {
    Directional,
    Neutral,
    Original,
}

fn parse_reflection_miss(value: Option<&str>) -> ReflectionMiss {
    match value.map(str::trim) {
        Some(v) if v.eq_ignore_ascii_case("neutral") => ReflectionMiss::Neutral,
        Some(v) if v == "0" || v.eq_ignore_ascii_case("off") => ReflectionMiss::Original,
        _ => ReflectionMiss::Directional,
    }
}

fn reflection_miss() -> ReflectionMiss {
    static MODE: OnceLock<ReflectionMiss> = OnceLock::new();
    *MODE.get_or_init(|| parse_reflection_miss(std::env::var("LARP_AMBIENT_REFLECTIONS").ok().as_deref()))
}

/// The share of the estimate with `LARP_AMBIENT` unset: Victory's GTX 1660
/// preset (4 and 2.5 too bright).
const SHARE: f32 = 1.8;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Set {
    Off,
    Estimate(f32),
    Constant(f32),
}

fn parse(set: Option<&str>) -> Set {
    let Some(set) = set else {
        return Set::Estimate(SHARE);
    };
    let number = |t: &str| t.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0);
    match set.trim().strip_prefix("constant:") {
        Some(level) => number(level).map_or(Set::Off, Set::Constant),
        None => number(set).map_or(Set::Off, Set::Estimate),
    }
}

fn set() -> Set {
    static SET: OnceLock<Set> = OnceLock::new();
    *SET.get_or_init(|| parse(std::env::var("LARP_AMBIENT").ok().as_deref()))
}

/// Whether the stand-in runs with `set` and host ray queries `queries`: only
/// where the title's rays find nothing.
fn on_with(set: Set, queries: bool) -> bool {
    set != Set::Off && !queries
}

/// Query only after the host is available; unknown capability keeps the original path.
fn host_queries() -> bool {
    static QUERIES: OnceLock<bool> = OnceLock::new();
    let Some(host) = host() else { return true; };
    *QUERIES.get_or_init(|| {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
        let result = unsafe { host.device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS5, (&raw mut options).cast(), std::mem::size_of_val(&options) as u32) };
        result.is_err() || options.RaytracingTier.0 >= D3D12_RAYTRACING_TIER_1_1.0
    })
}

/// Whether the stand-in is on.
pub(crate) fn on() -> bool {
    on_with(set(), host_queries())
}

/// Strength and radius of the creases' shade.
fn shade() -> [f32; 2] {
    static SET: OnceLock<[f32; 2]> = OnceLock::new();
    *SET.get_or_init(|| {
        let mut shade = [1.0, 0.6];
        let set = std::env::var("LARP_AMBIENT_SHADE").unwrap_or_default();
        for (to, v) in shade.iter_mut().zip(set.split(',')) {
            if let Ok(v) = v.trim().parse() {
                *to = v;
            }
        }
        shade
    })
}

/// The format a shader reads the depth plane of a texture of `format` as.
pub(crate) fn depth_read(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match format {
        DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_FLOAT => Some(DXGI_FORMAT_R32_FLOAT),
        DXGI_FORMAT_R32G8X24_TYPELESS | DXGI_FORMAT_D32_FLOAT_S8X24_UINT => Some(DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS),
        DXGI_FORMAT_R24G8_TYPELESS | DXGI_FORMAT_D24_UNORM_S8_UINT => Some(DXGI_FORMAT_R24_UNORM_X8_TYPELESS),
        _ => None,
    }
}

const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=10, b0), DescriptorTable(SRV(t0), UAV(u0)), UAV(u1), UAV(u2)"
#define CX 64
#define CY 36
#define CELLS (CX * CY)
#define PX 160
#define PY 90
#define NX (CX / 2)
#define NY (CY / 2)
#define CLUSTERS (NX * NY)
#define GROUP_BASE (2 * CELLS + 1)
uint member(uint group, uint lane) {
    return ((group / NX) * 2 + (lane >> 1)) * CX + (group % NX) * 2 + (lane & 1);
}
cbuffer Set : register(b0) {
    float level; float constant; float strength; float radius;
    float near; float tan_y; uint width; uint height;
    float follow; float most;
};
Texture2D<float> depth : register(t0);
// Cells: the light they send out (then, at CELLS, the slow mean), from
// CELLS + 1 on where they are.
RWStructuredBuffer<float4> cells : register(u1);
// Three a point: red, green and blue, each a mean and a direction.
RWStructuredBuffer<float4> points : register(u2);
static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);

// The point seen at a texel, in metres from the eye (x right, y up, z away).
float3 seen(int2 p, float2 size) {
    float d = depth.Load(int3(clamp(p, int2(0, 0), int2(size) - 1), 0));
    float z = min(near / max(d, 1e-7), 1000.0);
    float2 ndc = (float2(p) + 0.5) / size * 2.0 - 1.0;
    return float3(ndc.x * tan_y * size.x / size.y * z, -ndc.y * tan_y * z, z);
}

#ifdef KEEP
RWTexture2D<float3> radiance : register(u0);
[RootSignature(RS)]
[numthreads(8, 4, 1)]
void keep(uint3 at : SV_DispatchThreadID) {
    uint w, h;
    radiance.GetDimensions(w, h);
    float3 sum = 0;
    for (uint y = 0; y < 5; y++) for (uint x = 0; x < 5; x++) {
        uint2 p = uint2((float2(at.xy) + (float2(x, y) + 0.5) / 5.0) * float2(w, h) / float2(CX, CY));
        float3 c = max(radiance[p], 0.0);
        c = any(isnan(c)) || any(isinf(c)) ? 0.0 : c;
        // Lamps and glints count, but not for everything.
        c /= max(1.0, dot(c, LUMA) / 20.0);
        sum += c;
    }
    // Filter radiance before it drives both diffuse and reflected light.
    // Bound history to the current sample to limit trails during camera cuts.
    uint idx = at.y * CX + at.x;
    float4 prev = cells[idx];
    float3 cur = sum / 25.0;
    float3 slack = 0.55 * cur + 0.001;
    float3 prior = clamp(prev.rgb, cur - slack, cur + slack);
    if (prev.a == 1.0 && all(isfinite(prev.rgb)))
        cur = lerp(prior, cur, 0.24);
    cells[idx] = float4(cur, 1.0);
}
[RootSignature(RS)]
[numthreads(1, 1, 1)]
void mean() {
    float3 sum = 0;
    for (uint i = 0; i < CELLS; i++) sum += cells[i].rgb;
    float4 was = cells[CELLS];
    float3 now = sum / CELLS;
    // Symmetric response avoids accumulating flashes for hundreds of frames.
    float rate = follow;
    cells[CELLS] = float4(was.a == 1.0 && all(isfinite(was.rgb)) ? lerp(was.rgb, now, rate) : now, 1.0);
}
#endif

#ifdef PLACE
[RootSignature(RS)]
[numthreads(8, 4, 1)]
void place(uint3 at : SV_DispatchThreadID) {
    float2 size = float2(width, height);
    float3 p = seen(int2((float2(at.xy) + 0.5) * size / float2(CX, CY)), size);
    cells[CELLS + 1 + at.y * CX + at.x] = float4(p, p.z * p.z);
}
#endif

#ifdef CLUSTER
[RootSignature(RS)]
[numthreads(8, 2, 1)]
void cluster(uint3 at : SV_DispatchThreadID) {
    uint j = at.y * NX + at.x;
    float4 samples[4];
    float mass = 0;
    float3 center = 0, energy = 0;
    [unroll] for (uint k = 0; k < 4; ++k) {
        uint i = member(j, k);
        float4 sample_ = cells[CELLS + 1 + i];
        samples[k] = sample_;
        mass += sample_.w;
        center += sample_.xyz * sample_.w;
        energy += cells[i].rgb * sample_.w;
    }
    float inv = rcp(max(mass, 1e-8));
    center *= inv;
    float radius2 = 0;
    [unroll] for (uint k = 0; k < 4; ++k) {
        float3 d = samples[k].xyz - center;
        radius2 = max(radius2, dot(d, d));
    }
    cells[GROUP_BASE + j] = float4(center, mass);
    cells[GROUP_BASE + CLUSTERS + j] = float4(energy * inv, radius2);
}

groupshared uint fragmented;
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void classify(uint lane : SV_GroupIndex) {
    if (lane == 0u) fragmented = 0u;
    GroupMemoryBarrierWithGroupSync();
    uint bad = 0u;
    [loop] for (uint j = lane; j < CLUSTERS; j += 64u) {
        float z = cells[GROUP_BASE + j].z;
        float spread2 = cells[GROUP_BASE + CLUSTERS + j].w;
        bad += spread2 > 0.015625 * z * z ? 1u : 0u;
    }
    InterlockedAdd(fragmented, bad);
    GroupMemoryBarrierWithGroupSync();
    if (lane == 0u) {
        // A scattered depth field usually forces the exact branch in too
        // many lanes. Pick the exact kernel uniformly in that case.
        cells[GROUP_BASE + 2 * CLUSTERS] = float4(fragmented <= (CLUSTERS / 4) ? 1.0 : 0.0, fragmented, 0, 0);
    }
}
#endif

#ifdef GATHER
void accumulate(float4 c, float3 L, float3 p, float r2, inout float whole,
                inout float3 toward, inout float3 light, inout float3 red,
                inout float3 green, inout float3 blue) {
    float3 d = c.xyz - p;
    float dd = dot(d, d);
    float w = c.w / (dd + r2);
    float3 dir = d / sqrt(dd + 0.25 * r2);
    whole += w;
    toward += w * dir;
    light += w * L;
    red += w * L.r * dir;
    green += w * L.g * dir;
    blue += w * L.b * dir;
}

[RootSignature(RS)]
#if defined(GATHER_1660) || defined(GATHER_HIERARCHY)
// 32 lanes per group on Turing, without changing the per-point arithmetic
// or the order in which it visits the cells. PX is divisible by 16.
[numthreads(16, 2, 1)]
#else
[numthreads(8, 2, 1)]
#endif
void gather(uint3 at : SV_DispatchThreadID) {
    float2 size = float2(width, height);
    float3 p = seen(int2((float2(at.xy) + 0.5) * size / float2(PX, PY)), size);
    float r2 = 0.25 + 0.0025 * p.z * p.z;
    float whole = 0;
    float3 toward = 0, light = 0, red = 0, green = 0, blue = 0;
#ifdef GATHER_HIERARCHY
    [branch] if (cells[GROUP_BASE + 2 * CLUSTERS].x > 0.5) {
    [loop] for (uint j = 0; j < CLUSTERS; ++j) {
        float4 c = cells[GROUP_BASE + j];
        float4 color_radius = cells[GROUP_BASE + CLUSTERS + j];
        float3 d = c.xyz - p;
        // Collapse only a group geometrically small compared with its
        // distance from this point. Near geometry and depth edges stay exact.
        if (color_radius.w <= 0.01 * (dot(d, d) + 0.25 * r2)) {
            accumulate(c, color_radius.xyz, p, r2, whole, toward, light, red, green, blue);
        } else {
            [unroll] for (uint k = 0; k < 4; ++k) {
                uint i = member(j, k);
                accumulate(cells[CELLS + 1 + i], cells[i].rgb, p, r2, whole, toward, light, red, green, blue);
            }
        }
    }
    } else
#endif
    {
    for (uint i = 0; i < CELLS; i++) {
        float4 c = cells[CELLS + 1 + i];
        float3 L = cells[i].rgb;
        float3 d = c.xyz - p;
        float dd = dot(d, d);
        float w = c.w / (dd + r2);
        float3 dir = d / sqrt(dd + 0.25 * r2);
        whole += w;
        toward += w * dir;
        light += w * L;
        red += w * L.r * dir;
        green += w * L.g * dir;
        blue += w * L.b * dir;
    }
    }
    whole = max(whole, 1e-6);
    light /= whole;
    toward /= whole;
    uint at0 = (at.y * PX + at.x) * 3;
    points[at0] = float4(red / whole - light.r * toward, light.r);
    points[at0 + 1] = float4(green / whole - light.g * toward, light.g);
    points[at0 + 2] = float4(blue / whole - light.b * toward, light.b);
}
#endif

#ifdef REFLECT
RWTexture2D<float3> reflected : register(u0);
// Each texel of the reflections' image (half the picture's size): the light
// the points around send along the reflected direction, as `raise` takes it
// along the normal; `level` is the share.
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void reflect_light(uint3 at : SV_DispatchThreadID) {
    uint w, h;
    reflected.GetDimensions(w, h);
    if (at.x >= w || at.y >= h) return;
    float2 size = float2(width, height);
    int2 p = int2((float2(at.xy) + 0.5) * size / float2(w, h));
    float3 c = seen(p, size);
    // Nothing is reflected by the sky.
    if (c.z >= 999.0) return;
    // Luma-only ambient fallback, not directional colour inferred from the
    // current screen. Screen-space hits are still resolved by the title.
    // REFLECT uses the second root constant as the mode bit; RAISE uses
    // the same slot for its independent constant-diffuse mode.
    if (constant > 0.0) {
        float luma = dot(cells[CELLS].rgb, LUMA) * level;
        float neutral = isfinite(luma) ? clamp(luma, 0.0, 20.0) : 0.0;
        reflected[at.xy] = float3(neutral, neutral, neutral);
        return;
    }
    float3 l = seen(p + int2(-1, 0), size), r = seen(p + int2(1, 0), size);
    float3 u = seen(p + int2(0, -1), size), d = seen(p + int2(0, 1), size);
    float3 dx = abs(l.z - c.z) < abs(r.z - c.z) ? c - l : r - c;
    float3 dy = abs(u.z - c.z) < abs(d.z - c.z) ? c - u : d - c;
    float3 n = normalize(cross(dy, dx) + float3(0, 0, -1e-9));
    if (dot(n, c) > 0.0) n = -n;
    float3 v = normalize(c);
    float3 ray = v - 2.0 * dot(v, n) * n;
    float2 g = (float2(p) + 0.5) / size * float2(PX, PY) - 0.5;
    int2 g0 = int2(floor(g));
    float2 f = g - float2(g0);
    float4 sr = 0, sg = 0, sb = 0;
    float sum = 0;
    for (int k = 0; k < 4; k++) {
        int2 q = clamp(g0 + int2(k & 1, k >> 1), int2(0, 0), int2(PX, PY) - 1);
        float z = seen(int2((float2(q) + 0.5) * size / float2(PX, PY)), size).z;
        float2 b = float2(k & 1 ? f.x : 1 - f.x, k >> 1 ? f.y : 1 - f.y);
        float wgt = (b.x * b.y + 1e-3) / (0.02 + abs(z - c.z) / c.z);
        uint at0 = (q.y * PX + q.x) * 3;
        sr += wgt * points[at0];
        sg += wgt * points[at0 + 1];
        sb += wgt * points[at0 + 2];
        sum += wgt;
    }
    float3 all = float3(sr.w, sg.w, sb.w) / sum;
    // Radiance from the first moments: three times the direction's share
    // for an even spread of directions, a little less for a smooth image.
    float3 found = all + 2.0 * float3(dot(sr.xyz, ray), dot(sg.xyz, ray), dot(sb.xyz, ray)) / sum;
    found = clamp(found, 0.1 * all, 3.0 * all);
    found = lerp(found, cells[CELLS].rgb, 0.2) * level;
    reflected[at.xy] = any(isnan(found)) || any(isinf(found)) ? 0.0 : max(found, 0.0);
}
#endif

#ifdef RAISE
RWTexture2D<uint> light : register(u0);
float3 unpack(uint v) {
    return float3(v & 511, (v >> 9) & 511, (v >> 18) & 511) * exp2(float(v >> 27) - 24.0);
}
uint pack(float3 c) {
    c = clamp(c, 0.0, 65408.0);
    float top = max(c.r, max(c.g, c.b));
    int e = clamp(int(floor(log2(max(top, 1e-9)))) + 16, 0, 31);
    float scale = exp2(float(24 - e));
    if (top * scale >= 511.5) { e = min(e + 1, 31); scale = exp2(float(24 - e)); }
    uint3 m = min(uint3(c * scale + 0.5), 511u);
    return m.r | (m.g << 9) | (m.b << 18) | (uint(e) << 27);
}
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void raise(uint3 at : SV_DispatchThreadID) {
    float2 size = float2(width, height);
    if (at.x >= width || at.y >= height) return;
    int2 p = int2(at.xy);
    float3 c = seen(p, size);
    float3 l = seen(p + int2(-1, 0), size), r = seen(p + int2(1, 0), size);
    float3 u = seen(p + int2(0, -1), size), d = seen(p + int2(0, 1), size);
    float3 dx = abs(l.z - c.z) < abs(r.z - c.z) ? c - l : r - c;
    float3 dy = abs(u.z - c.z) < abs(d.z - c.z) ? c - u : d - c;
    float3 n = normalize(cross(dy, dx) + float3(0, 0, -1e-9));
    if (dot(n, c) > 0.0) n = -n;
    // How open it is (as in beloooo's cd9f78ce).
    float open = 1.0;
    float px = min(radius * size.y / (2.0 * tan_y * c.z), 128.0);
    if (strength > 0.0 && px >= 1.5 && c.z < 400.0) {
        float sum = 0.0;
        const int N = 12;
        for (int i = 0; i < N; i++) {
            float a = i * 2.399963;
            float2 o = float2(cos(a), sin(a)) * (((i + 0.5) / N) * px);
            float3 v = seen(p + int2(round(o)), size) - c;
            float vv = dot(v, v);
            float over = dot(v, n) - 0.0025 * c.z - 0.002;
            sum += max(over, 0.0) / sqrt(vv + 1e-6) * saturate(1.0 - vv / (radius * radius));
        }
        open = max(0.32, 1.0 - strength * 2.0 * sum / N);
    }
    float3 found;
    if (constant > 0.0) {
        found = float3(1.0, 0.98, 0.94) * constant * open;
        light[p] = pack(found);
        return;
    }
    // Between the four points around, those at its own depth first; which
    // four depends only on projected position to avoid grain.
    float2 g = (float2(p) + 0.5) / size * float2(PX, PY) - 0.5;
    int2 g0 = int2(floor(g));
    float2 f = g - float2(g0);
    float4 sr = 0, sg = 0, sb = 0;
    float sum = 0;
    for (int k = 0; k < 4; k++) {
        int2 q = clamp(g0 + int2(k & 1, k >> 1), int2(0, 0), int2(PX, PY) - 1);
        float z = seen(int2((float2(q) + 0.5) * size / float2(PX, PY)), size).z;
        float2 b = float2(k & 1 ? f.x : 1 - f.x, k >> 1 ? f.y : 1 - f.y);
        float w = (b.x * b.y + 1e-3) / (0.02 + abs(z - c.z) / c.z);
        uint at0 = (q.y * PX + q.x) * 3;
        sr += w * points[at0];
        sg += w * points[at0 + 1];
        sb += w * points[at0 + 2];
        sum += w;
    }
    float3 all = float3(sr.w, sg.w, sb.w) / sum;
    // Retain the local directional contrast even when history supplies fill.
    float3 moment = float3(dot(sr.xyz, n), dot(sg.xyz, n), dot(sb.xyz, n)) / sum;
    float3 history = cells[CELLS].rgb;
    float localY = dot(all, LUMA);
    float historyY = dot(history, LUMA);
    float fill = saturate(1.0 - localY / max(historyY, 1e-6));
    float3 base = lerp(all, history, 0.32 + 0.20 * fill);
    found = clamp(base + 1.1 * moment, 0.35 * base, 2.5 * base) * level;
    float3 was = unpack(light[p]);
    // Magenta/violet garbage the probes' memory held (green far under red and
    // blue), and the bluer kind of it: dropped, as VIctory-Belobug-AMD does.
    // The sky's light keeps green above 0.4x blue, sunsets keep blue low, so
    // neither is touched.
    if (was.g < 0.5 * min(was.r, was.b) && max(was.r, was.b) > 0.02) was = 0.0;
    if (was.b > 2.5 * was.g && was.b > was.r && was.b > 0.02) was = 0.0;
    // What the program left counts as far as it can be true: the sky's light
    // outdoors, not the blocks of other memory.
    float top = max(dot(found, LUMA) * most, 1e-6);
    float has = dot(was, LUMA);
    was *= min(1.0, top / max(has, 1e-6));
    light[p] = pack(max(was, found) * open);
}
#endif
"#;

/// Bytes of the cells' buffer and of the points'.
const CELLS: u64 = 64 * 36;
const CELL_BYTES: u64 = (2 * CELLS + 1) * 16;
const CLUSTER_BYTES: u64 = (2 * (CELLS / 4) + 1) * 16;
const POINT_BYTES: u64 = 160 * 90 * 48;
/// View pairs (depth, image) the pass cycles through in its heap: far more
/// than the dispatches of the frames in flight.
const PAIRS: u32 = 256;

struct Pass {
    root: ID3D12RootSignature,
    keep: ID3D12PipelineState,
    mean: ID3D12PipelineState,
    place: ID3D12PipelineState,
    cluster: Option<(ID3D12PipelineState, ID3D12PipelineState)>,
    gather: ID3D12PipelineState,
    gather_groups_x: u32,
    raise: ID3D12PipelineState,
    reflect: ID3D12PipelineState,
    cells: ID3D12Resource,
    points: ID3D12Resource,
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn make(device: &ID3D12Device, buffer: impl Fn(u64) -> Option<ID3D12Resource>) -> windows::core::Result<Pass> {
    let mut root: Option<ID3D12RootSignature> = None;
    let mut pipeline = |part: &str, entry| -> windows::core::Result<ID3D12PipelineState> {
        let code = crate::host::compile(&format!("#define {part}\n{SOURCE}"), entry, s!("cs_5_1"))?;
        // SAFETY: the root signature is inside the shader; plain creations.
        unsafe {
            if root.is_none() {
                root = Some(device.CreateRootSignature(0, &code)?);
            }
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            device.CreateComputePipelineState(&desc)
        }
    };
    let keep = pipeline("KEEP", s!("keep"))?;
    let mean = pipeline("KEEP", s!("mean"))?;
    let place = pipeline("PLACE", s!("place"))?;
    let hierarchy = if std::env::var("LARP_AMBIENT_HIERARCHY").as_deref() == Ok("1") {
        pipeline("CLUSTER", s!("cluster"))
            .and_then(|cluster| {
                let classify = pipeline("CLUSTER", s!("classify"))?;
                pipeline("GATHER\n#define GATHER_HIERARCHY", s!("gather"))
                    .map(|gather| ((cluster, classify), gather))
            })
            .inspect_err(|e| tracing::warn!(error = %e, "ambient hierarchy unavailable; keeping exact gather"))
            .ok()
    } else {
        None
    };
    let gather_1660 = if hierarchy.is_none() && std::env::var("LARP_AMBIENT_GATHER_1660").as_deref() == Ok("1") {
        pipeline("GATHER\n#define GATHER_1660", s!("gather"))
            .inspect_err(|e| tracing::warn!(error = %e, "ambient gather 1660 unavailable; using original"))
            .ok()
    } else {
        None
    };
    let (cluster, gather, gather_groups_x) = if let Some((cluster, gather)) = hierarchy {
        tracing::info!("ambient gather: experimental 2x2 hierarchy");
        (Some(cluster), gather, 10)
    } else if let Some(optimized) = gather_1660 {
        tracing::info!("ambient gather: 1660 16x2 groups");
        (None, optimized, 10)
    } else {
        (None, pipeline("GATHER", s!("gather"))?, 20)
    };
    let raise = pipeline("RAISE", s!("raise"))?;
    let reflect = pipeline("REFLECT", s!("reflect_light"))?;
    let made = |bytes| buffer(bytes).ok_or_else(windows::core::Error::empty);
    let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    // SAFETY: plain heap creation and queries.
    let (views, cpu, gpu, step) = unsafe {
        let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: kind,
            NumDescriptors: 2 * PAIRS,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        })?;
        let cpu = views.GetCPUDescriptorHandleForHeapStart().ptr;
        let gpu = views.GetGPUDescriptorHandleForHeapStart().ptr;
        (views, cpu, gpu, device.GetDescriptorHandleIncrementSize(kind))
    };
    let cell_bytes = CELL_BYTES + if cluster.is_some() { CLUSTER_BYTES } else { 0 };
    Ok(Pass {
        root: root.ok_or_else(windows::core::Error::empty)?,
        keep,
        mean,
        place,
        cluster,
        gather,
        gather_groups_x,
        raise,
        reflect,
        cells: made(cell_bytes)?,
        points: made(POINT_BYTES)?,
        views,
        cpu,
        gpu,
        step,
        next: AtomicU32::new(0),
    })
}

fn pass() -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| {
        let host = host()?;
        make(&host.device, |bytes| host.uav_buffer(crate::hostmem::Pool::RayTracing, bytes))
            .inspect_err(|e| tracing::warn!(error = %e, "no stand-in for the indirect light"))
            .ok()
    })
    .as_ref()
}

fn uav_barrier(list: &ID3D12GraphicsCommandList) {
    let barrier = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
    // SAFETY: an open list; the barrier names no resource.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

/// Whether the light of a frame has been kept: the estimate has something
/// to begin with.
static KEPT: AtomicBool = AtomicBool::new(false);
/// Whether the resolve's stand-in has gathered the points once: reflections
/// take them from then on (those of the frame before, as the miss program
/// runs before the resolve) instead of gathering them again.
static GATHERED: AtomicBool = AtomicBool::new(false);

/// After the title's program of that role, in `list`: `image` is the image
/// it just wrote (in the unordered-access state), `depth` the scene's depth
/// it read ([`Role::Resolve`], [`Role::Miss`]; readable by compute). Sets the list's view
/// heap, compute root signature and pipeline of its own; false if it
/// recorded nothing.
pub(crate) fn after(list: &HostList, role: Role, image: &ID3D12Resource, depth: Option<&ID3D12Resource>) -> bool {
    let miss = if role == Role::Miss { reflection_miss() } else { ReflectionMiss::Directional };
    if miss == ReflectionMiss::Original {
        return false;
    }
    let Some(pass) = pass() else {
        return false;
    };
    let (level, constant) = match (set(), role) {
        (Set::Off, _) => return false,
        // Reflections only of the estimate: the constant keeps no light.
        (Set::Constant(_), Role::Miss | Role::Radiance) => return false,
        (Set::Estimate(_), Role::Miss) => (REFLECTED, 0.0f32),
        (Set::Estimate(level), _) => (level, 0.0f32),
        (Set::Constant(level), _) => (0.0, level),
    };
    // The estimate needs a frame's light kept first.
    if role != Role::Radiance && constant == 0.0 && !KEPT.load(Ordering::Relaxed) {
        return false;
    }
    // SAFETY: live resources.
    let (of, seen) = unsafe { (image.GetDesc(), depth.map(|d| d.GetDesc())) };
    let depth_format = match (role, &seen) {
        (Role::Radiance, _) => None,
        (_, Some(d)) => match depth_read(d.Format) {
            Some(f) => Some(f),
            None => return false,
        },
        (_, None) => return false,
    };
    static SAID: Mutex<[u32; 3]> = Mutex::new([0; 3]);
    {
        let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
        let said = &mut said[role as usize];
        if *said < 2 {
            *said += 1;
            tracing::info!(?role, width = of.Width, height = of.Height, level, constant, "a stand-in for the indirect light");
        }
    }
    let Some(host) = host() else {
        return false;
    };
    let pair = pass.next.fetch_add(1, Ordering::Relaxed) % PAIRS;
    let cpu = |i: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + ((2 * pair + i) * pass.step) as usize };
    let table = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(2 * pair * pass.step) };
    let depth_view = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: depth_format.unwrap_or(DXGI_FORMAT_R32_FLOAT),
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
        },
    };
    let image_view = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: of.Format,
        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    let [strength, radius] = shade();
    let floats = [level, constant, strength, radius, 0.1, 0.45];
    let mut words = [0u32; 10];
    for (to, v) in words.iter_mut().zip(floats) {
        *to = v.to_bits();
    }
    let size = seen.map_or([of.Width as u32, of.Height], |d| [d.Width as u32, d.Height]);
    if miss == ReflectionMiss::Neutral {
        words[1] = 1.0f32.to_bits();
    }
    words[6] = size[0];
    words[7] = size[1];
    words[8] = 0.04f32.to_bits();
    words[9] = 4.0f32.to_bits();
    list.keep(&pass.views);
    list.keep(&pass.cells);
    list.keep(&pass.points);
    list.keep(image);
    if let Some(depth) = depth {
        list.keep(depth);
    }
    crate::cardzones::mark(list, 0xA3B1_E470, || "layer: the stand-in for the indirect light".into());
    let l = &list.list;
    // SAFETY: an open list; slots of our heap, the pair not reused while
    // the frames in flight can read it; the title's program has just used
    // both textures, so they are in the states these views need; buffers
    // the list keeps.
    unsafe {
        host.device.CreateShaderResourceView(depth, Some(&depth_view), cpu(0));
        host.device.CreateUnorderedAccessView(image, None::<&ID3D12Resource>, Some(&image_view), cpu(1));
        uav_barrier(l);
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetComputeRoot32BitConstants(0, 10, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, table);
        l.SetComputeRootUnorderedAccessView(2, pass.cells.GetGPUVirtualAddress());
        l.SetComputeRootUnorderedAccessView(3, pass.points.GetGPUVirtualAddress());
        let run = |pso: &ID3D12PipelineState, x, y, z| {
            l.SetPipelineState(pso);
            l.Dispatch(x, y, z);
            uav_barrier(l);
        };
        match role {
            Role::Radiance => {
                run(&pass.keep, 8, 9, 1);
                run(&pass.mean, 1, 1, 1);
                KEPT.store(true, Ordering::Relaxed);
            }
            Role::Resolve => {
                if constant == 0.0 {
                    run(&pass.place, 8, 9, 1);
                    if let Some((cluster, classify)) = &pass.cluster {
                        crate::cardzones::mark(list, 0xA3B1_E473, || "layer: ambient cluster".into());
                        run(cluster, 4, 9, 1);
                        run(classify, 1, 1, 1);
                    }
                    crate::cardzones::mark(list, 0xA3B1_E471, || "layer: ambient gather".into());
                    run(&pass.gather, pass.gather_groups_x, 45, 1);
                    crate::cardzones::mark(list, 0xA3B1_E472, || "layer: ambient apply".into());
                    GATHERED.store(true, Ordering::Relaxed);
                }
                run(&pass.raise, of.Width.div_ceil(8) as u32, of.Height.div_ceil(8), 1);
            }
            Role::Miss => {
                // The resolve's points of the frame before (its light only:
                // the depth read is this frame's); gathered here only until
                // the resolve has gathered them once.
                if miss == ReflectionMiss::Directional && !GATHERED.load(Ordering::Relaxed) {
                    run(&pass.place, 8, 9, 1);
                    if let Some((cluster, classify)) = &pass.cluster {
                        crate::cardzones::mark(list, 0xA3B1_E473, || "layer: ambient cluster".into());
                        run(cluster, 4, 9, 1);
                        run(classify, 1, 1, 1);
                    }
                    crate::cardzones::mark(list, 0xA3B1_E471, || "layer: ambient gather".into());
                    run(&pass.gather, pass.gather_groups_x, 45, 1);
                    crate::cardzones::mark(list, 0xA3B1_E472, || "layer: ambient apply".into());
                }
                run(&pass.reflect, of.Width.div_ceil(8) as u32, of.Height.div_ceil(8), 1);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflection_miss_modes_are_separate_from_diffuse() {
        assert_eq!(parse_reflection_miss(None), ReflectionMiss::Directional);
        assert_eq!(parse_reflection_miss(Some(" neutral ")), ReflectionMiss::Neutral);
        assert_eq!(parse_reflection_miss(Some("off")), ReflectionMiss::Original);
        assert_eq!(parse_reflection_miss(Some("0")), ReflectionMiss::Original);
        assert_eq!(parse_reflection_miss(Some("unknown")), ReflectionMiss::Directional);
        assert_eq!(parse(None), Set::Estimate(SHARE));
    }

    #[test]
    fn settings() {
        assert_eq!(parse(None), Set::Estimate(SHARE));
        assert_eq!(parse(Some("")), Set::Off);
        assert_eq!(parse(Some("off")), Set::Off);
        assert_eq!(parse(Some("0")), Set::Off);
        assert_eq!(parse(Some("0.8")), Set::Estimate(0.8));
        assert_eq!(parse(Some(" 1.8 ")), Set::Estimate(1.8));
        assert_eq!(parse(Some("constant:0.3")), Set::Constant(0.3));
        assert_eq!(parse(Some("constant:nan")), Set::Off);
    }

    #[test]
    fn ambient_off_while_host_ray_tracing_is_ready() {
        assert!(!on_with(Set::Estimate(SHARE), true));
        assert!(!on_with(Set::Constant(0.3), true));
        assert!(on_with(Set::Estimate(SHARE), false));
        assert!(!on_with(Set::Off, false));
    }

    #[test]
    fn roles_by_name() {
        assert_eq!(role(b"..CS_ScreenProbes_TemporalResolve_a911b49c_Wrapped.."), Some(Role::Resolve));
        assert_eq!(role(b"..CS_CacheScreenSpaceRadiance_eed2fc35.."), Some(Role::Radiance));
        assert_eq!(role(b"CS_TemporalResolve"), None);
        assert_eq!(role(b"..CS_RayMiss_de6b91a6_Wrapped.."), Some(Role::Miss));
        assert_eq!(role(b"..CS_RayMiss_Volumetrics_3c5d8c00_Wrapped.."), None);
        assert_eq!(role(b"..CS_ScreenProbe_RayMiss_80a88544_Wrapped.."), None);
    }

    #[test]
    fn depth_planes_are_read_as_floats() {
        assert_eq!(depth_read(DXGI_FORMAT_R32_TYPELESS), Some(DXGI_FORMAT_R32_FLOAT));
        assert_eq!(depth_read(DXGI_FORMAT_D32_FLOAT), Some(DXGI_FORMAT_R32_FLOAT));
        assert_eq!(depth_read(DXGI_FORMAT_R32G8X24_TYPELESS), Some(DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS));
        assert_eq!(depth_read(DXGI_FORMAT_R24G8_TYPELESS), Some(DXGI_FORMAT_R24_UNORM_X8_TYPELESS));
        assert_eq!(depth_read(DXGI_FORMAT_R11G11B10_FLOAT), None);
    }

    /// The passes compile with the system's compiler and the host takes them.
    #[test]
    fn the_passes_build() {
        for (part, entry) in [("KEEP", s!("keep")), ("KEEP", s!("mean")), ("PLACE", s!("place")), ("GATHER", s!("gather")), ("GATHER\n#define GATHER_1660", s!("gather")), ("CLUSTER", s!("cluster")), ("CLUSTER", s!("classify")), ("GATHER\n#define GATHER_HIERARCHY", s!("gather")), ("RAISE", s!("raise")), ("REFLECT", s!("reflect_light"))] {
            crate::host::compile(&format!("#define {part}\n{SOURCE}"), entry, s!("cs_5_1")).expect(part);
        }
        let Some(host) = host() else {
            return;
        };
        make(&host.device, |bytes| host.uav_buffer(crate::hostmem::Pool::RayTracing, bytes)).expect("the passes");
    }
}
