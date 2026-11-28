//! Typed equivalents of the early GDI call-frame and local-heap entry points.

use crate::Error;

/// Use the OEM descriptor's low byte for locals and high byte for the number
/// of arguments to consume. Each word in the native frame is 32 bits.
pub fn gdi_farframe<'a, T>(
    descriptor: u32,
    stack: &mut [u32],
    arguments: &mut &'a [u32],
    call: impl FnOnce(&mut [u32], &[u32]) -> T,
) -> Result<T, Error> {
    if descriptor > u32::from(u16::MAX) {
        return Err(Error::InvalidParameter);
    }
    let locals = (descriptor & 255) as usize;
    let params = (descriptor >> 8) as usize;
    let locals = stack.get_mut(..locals).ok_or(Error::ScratchTooSmall)?;
    let (parameters, remainder) = arguments
        .split_at_checked(params)
        .ok_or(Error::InvalidParameter)?;
    let result = call(locals, parameters);
    *arguments = remainder;
    Ok(result)
}

pub trait LocalHeap {
    type Block;

    fn allocate(&mut self, flags: u32, bytes: u32) -> Option<Self::Block>;
    fn free(&mut self, block: Self::Block);
}

/// Probe the local heap with the allocation used by GDIINITAPP.
///
/// Windows 1.01 GDI.EXE 1:1A18 requests 4096 bytes with LMEM_MOVEABLE
/// and LMEM_ZEROINIT, then releases the block on success.
pub fn gdi_init_app(heap: &mut impl LocalHeap) -> bool {
    let Some(block) = heap.allocate(0x42, 4096) else {
        return false;
    };
    heap.free(block);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_reserves_locals_and_consumes_only_its_arguments() {
        let mut stack = [0; 3];
        let mut args = [70_000, 80_000, 90_000].as_slice();
        let result = gdi_farframe(0x0201, &mut stack, &mut args, |locals, arguments| {
            locals[0] = arguments[0] + arguments[1];
            locals[0] * 2
        });
        assert_eq!(result, Ok(300_000));
        assert_eq!(args, [90_000]);
        assert_eq!(stack, [150_000, 0, 0]);
        assert_eq!(
            gdi_farframe(0x0104, &mut stack, &mut args, |_, _| panic!()),
            Err::<(), _>(Error::ScratchTooSmall)
        );
        assert_eq!(
            gdi_farframe(0x0201, &mut stack, &mut args, |_, _| panic!()),
            Err::<(), _>(Error::InvalidParameter)
        );
        assert_eq!(args, [90_000]);
    }

    #[test]
    fn init_app_probes_real_heap_capacity_and_releases_the_block() {
        struct Arena {
            bytes_free: u32,
            released: u32,
        }
        impl LocalHeap for Arena {
            type Block = u32;

            fn allocate(&mut self, flags: u32, bytes: u32) -> Option<Self::Block> {
                assert_eq!((flags, bytes), (0x42, 4096));
                self.bytes_free = self.bytes_free.checked_sub(bytes)?;
                Some(bytes)
            }

            fn free(&mut self, block: Self::Block) {
                self.bytes_free += block;
                self.released += 1;
            }
        }
        let mut heap = Arena {
            bytes_free: 4095,
            released: 0,
        };
        assert!(!gdi_init_app(&mut heap));
        assert_eq!((heap.bytes_free, heap.released), (4095, 0));
        heap.bytes_free += 1;
        assert!(gdi_init_app(&mut heap));
        assert_eq!((heap.bytes_free, heap.released), (4096, 1));
    }
}
