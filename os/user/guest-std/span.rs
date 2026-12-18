//! Borrowed bytes for the synchronous C ABI between the two compilers.
#[repr(C)]
pub struct Span {
    ptr: *const u8,
    len: usize,
}

impl Span {
    pub fn new(b: &[u8]) -> Self {
        Self {
            ptr: b.as_ptr(),
            len: b.len(),
        }
    }

    /// The original slice must remain live and immutable during this borrow.
    pub unsafe fn bytes(&self) -> &[u8] {
        unsafe { core::slice::from_raw_parts(self.ptr, self.len) }
    }
}
