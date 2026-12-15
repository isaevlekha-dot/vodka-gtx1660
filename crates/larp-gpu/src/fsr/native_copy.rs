
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT};
use windows::core::Interface;
use crate::host::HostList;
use crate::object::This;

fn exact_1080(render: [u32; 2], output: [u32; 2]) -> bool {
    render == [1920, 1080] && output == render
}

/// Copy the active rectangle without running an upscale or generating a frame.
/// Only the audited full-HD FP16 pair is eligible. Other configurations keep
/// the existing upscaler path rather than guessing a typeless conversion.
pub(super) fn record(list: &HostList, title: &super::DispatchUpscale) -> bool {
    if !exact_1080(title.render, title.upscale) { return false; }
    let src = title.resources[0].resource as This;
    let dst = title.resources[super::OUTPUT].resource as This;
    let (Some(a), Some(b)) = (crate::dlss::input_resource(list, src), crate::dlss::output_resource(list, dst)) else { return false; };
    let fits = |d: D3D12_RESOURCE_DESC| d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && d.Format == DXGI_FORMAT_R16G16B16A16_FLOAT && d.SampleDesc.Count == 1
        && d.DepthOrArraySize == 1 && d.Width >= 1920 && d.Height >= 1080;
    if a.as_raw() == b.as_raw() || !fits(unsafe { a.GetDesc() }) || !fits(unsafe { b.GetDesc() }) {
        return false;
    }

    const COPY_SOURCE: u32 = 0x800;
    const COPY_DEST: u32 = 0x400;
    let from_state = crate::ffx::legacy_state(title.resources[0].state);
    let into_state = crate::ffx::legacy_state(title.resources[super::OUTPUT].state);
    let barrier = |resource: This, from, to| {
        if from != to { crate::barriers::title_transition(list, resource as usize, 0, from, to); }
    };
    barrier(src, from_state, COPY_SOURCE);
    barrier(dst, into_state, COPY_DEST);
    // title_transition queues enhanced barriers by default. Flush before the copy.
    list.note_gpu_work();
    // SAFETY: open command list, live FP16 resources, non-overlapping
    // subresources as required by the game's original read-to-write pass.
    unsafe {
        let at = |t: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::transmute_copy(t),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        let rect = D3D12_BOX { left: 0, top: 0, front: 0, right: 1920, bottom: 1080, back: 1 };
        list.list.CopyTextureRegion(&at(b), 0, 0, 0, &at(a), Some(&rect));
    }
    list.keep(a);
    list.keep(b);
    barrier(dst, COPY_DEST, into_state);
    barrier(src, COPY_SOURCE, from_state);
    true
}

#[test]
fn native_copy_requires_exact_unscaled_1080p() {
    assert!(exact_1080([1920, 1080], [1920, 1080]));
    assert!(!exact_1080([1920, 1072], [1920, 1080]));
    assert!(!exact_1080([1280, 720], [1920, 1080]));
    assert!(!exact_1080([2560, 1440], [2560, 1440]));
}
