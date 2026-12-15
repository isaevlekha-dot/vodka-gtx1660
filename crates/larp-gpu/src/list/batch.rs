//! Temporary CPU-side list submission buffers. Does not own GPU resources.

// The heavy traced submissions group around 32-35 lists. Keep room for 36
// (supported with smallvec's existing features), then grow normally on the heap.
pub(crate) const INLINE_LISTS: usize = 36;
pub(crate) type SubmitStorage<T> = smallvec::SmallVec<[T; INLINE_LISTS]>;
