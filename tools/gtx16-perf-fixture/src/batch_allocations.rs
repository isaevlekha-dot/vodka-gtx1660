//! CPU-only allocation count for the four submit staging collections.
use crate::batch::{INLINE_LISTS, SubmitStorage};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::sync::Arc;

thread_local! {
    static CALLS: Cell<Option<usize>> = const { Cell::new(None) };
}

struct CountingAlloc;

fn note() {
    // Other fixture tests and test harness threads aren't counted.
    let _ = CALLS.try_with(|calls| {
        if let Some(n) = calls.get() {
            calls.set(Some(n + 1));
        }
    });
}

// SAFETY: behavior and layout rules are unchanged; every call goes to System.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, bytes: usize) -> *mut u8 {
        note();
        unsafe { System.realloc(ptr, layout, bytes) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

fn count(f: impl FnOnce()) -> usize {
    CALLS.with(|calls| {
        assert_eq!(calls.replace(Some(0)), None);
        struct Reset<'a>(&'a Cell<Option<usize>>);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.set(None);
            }
        }
        let _reset = Reset(calls);
        f();
        calls.get().unwrap()
    })
}

fn old(batch: &[Arc<usize>]) {
    let mut out = Vec::with_capacity(batch.len());
    let mut slots = Vec::with_capacity(batch.len());
    let mut pending = Vec::new();
    let mut promoted = smallvec::SmallVec::<[Arc<usize>; 8]>::new();
    for r in batch {
        out.push(**r);
        slots.push(Some(r.clone()));
        pending.push(r.clone());
        promoted.push(r.clone());
    }
    black_box((&out, &slots, &pending, &promoted));
}

fn new(batch: &[Arc<usize>]) {
    let mut out = SubmitStorage::with_capacity(batch.len());
    let mut slots = SubmitStorage::with_capacity(batch.len());
    let mut pending = SubmitStorage::new();
    let mut promoted = SubmitStorage::new();
    for r in batch {
        out.push(**r);
        slots.push(Some(r.clone()));
        pending.push(r.clone());
        promoted.push(r.clone());
    }
    black_box((&out, &slots, &pending, &promoted));
}

#[test]
fn observed_widths_avoid_temporary_buffer_allocations() {
    for len in [1, 8, 32, 33, 34, 35, INLINE_LISTS] {
        // Model the upper bound where all lists need staging. The Arcs already exist.
        let batch: Vec<_> = (0..len).map(Arc::new).collect();
        let legacy = count(|| old(&batch));
        let inline = count(|| new(&batch));
        assert!(legacy > 0, "{len}: the control must allocate");
        assert_eq!(inline, 0, "{len}: no staging buffer spills");
        println!("width={len} legacy_alloc_or_realloc={legacy} inline_alloc_or_realloc={inline}");
    }
}

#[test]
fn above_inline_limit_spills_without_losing_order_duplicates_or_references() {
    let values: Vec<_> = (0..INLINE_LISTS + 12).map(Arc::new).collect();
    let mut pending = SubmitStorage::new();
    for value in values.iter().chain(values.iter().rev()) {
        pending.push(value.clone());
    }
    assert!(pending.spilled());
    assert_eq!(pending.len(), values.len() * 2);
    assert!(pending.iter().zip(values.iter().chain(values.iter().rev())).all(|(a,b)| Arc::ptr_eq(a,b)));
    drop(pending);
    assert!(values.iter().all(|a| Arc::strong_count(a) == 1));
}
