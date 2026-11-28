#![no_std]

//! Process entry and system-call interfaces for DCPU32-ELF1 guests.

use core::{ffi::CStr, marker::PhantomData};

/// The four words passed to process entry in A. The loader supplies all storage.
#[repr(C)]
pub struct StartBlock {
    pub version: u32,
    pub argc: u32,
    pub argv: *const *const core::ffi::c_char,
    pub envp: *const *const core::ffi::c_char,
}

/// The argument vector borrows the loader's process-lifetime storage.
pub struct Args<'a> {
    argv: *const *const core::ffi::c_char,
    count: usize,
    storage: PhantomData<&'a StartBlock>,
}

impl<'a> Args<'a> {
    /// Borrows the argument vector of a DCPU32-ELF1 process.
    ///
    /// # Safety
    /// `block` must be an initialized loader-provided header. For version 1,
    /// `argv` must address an array of argc valid pointers followed by null.
    /// Each pointer must reference an initialized NUL-terminated byte string
    /// contained in one allocation and shorter than isize::MAX bytes. The
    /// array and those strings must remain readable and immutable for 'a.
    pub unsafe fn from_start(block: &'a StartBlock) -> Option<Self> {
        if block.version != 1 || block.argc > i32::MAX as u32 || block.argv.is_null() {
            return None;
        }
        Some(Self {
            argv: block.argv,
            count: block.argc as usize,
            storage: PhantomData,
        })
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Arguments are byte strings. Non-UTF-8 and empty arguments are preserved.
    pub fn get(&self, index: usize) -> Option<&'a [u8]> {
        if index >= self.count {
            return None;
        }
        // The range check and the constructor contract cover both reads.
        let ptr = unsafe { self.argv.add(index).read() };
        Some(unsafe { CStr::from_ptr(ptr) }.to_bytes())
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &'a [u8]> + '_ {
        (0..self.count).map(|i| self.get(i).expect("argument index in range"))
    }
}

/// One reply according to the DCPU-32 microkernel ABI.
pub struct Reply {
    pub status: i32,
    pub endpoint: u32,
    pub words: [u32; 4],
}

/// Invokes a kernel-specific service using the six DCPU-32 ABI registers.
/// The staging compiler's ECALL lowers to one guest SYS at the boundary.
///
/// # Safety
/// The service may access guest memory. The caller must satisfy its
/// pointer, extent, lifetime and aliasing requirements for all message words.
#[cfg(all(target_arch = "riscv32", not(feature = "native-llvm")))]
#[inline]
pub unsafe fn syscall(service: u32, endpoint: u32, words: [u32; 4]) -> Reply {
    let [mut b, mut c, mut x, mut y] = words;
    let mut a = endpoint;
    let mut ex = service;
    // No nomem/readonly option: shared memory is observable by the service.
    unsafe {
        core::arch::asm!(
            "ecall",
            inout("a0") a, inout("a1") b, inout("a2") c,
            inout("a3") x, inout("a4") y, inout("a7") ex,
            options(nostack)
        );
    }
    Reply {
        status: ex as i32,
        endpoint: a,
        words: [b, c, x, y],
    }
}

/// Invoke SYS through the native DCPU32 assembly routine in the LLVM runtime.
///
/// # Safety
/// All guest pointers passed to the service must satisfy its ABI.
#[cfg(all(target_arch = "riscv32", feature = "native-llvm"))]
#[inline]
pub unsafe fn syscall(service: u32, endpoint: u32, words: [u32; 4]) -> Reply {
    unsafe extern "C" {
        fn __dcpu32_syscall(message: *mut [u32; 6]);
    }
    let [b, c, x, y] = words;
    let mut message = [service, endpoint, b, c, x, y];
    unsafe { __dcpu32_syscall(&mut message) };
    let [status, endpoint, b, c, x, y] = message;
    Reply {
        status: status as i32,
        endpoint,
        words: [b, c, x, y],
    }
}

/// Services provided by examples/handler.s.
#[cfg(target_arch = "riscv32")]
pub mod dev {
    /// Writes bytes synchronously; each service call consumes one byte.
    pub fn write(bytes: &[u8]) -> Result<(), i32> {
        for &byte in bytes {
            // The development supervisor takes a byte value and no addresses.
            let reply = unsafe { super::syscall(1, 0, [u32::from(byte), 0, 0, 0]) };
            if reply.status != 0 {
                return Err(reply.status);
            }
        }
        Ok(())
    }

    pub fn halt() -> ! {
        unsafe { super::syscall(0, 0, [0; 4]) };
        // Service 0 stops the development supervisor. Preserve the diverging
        // entry contract even when embedded under a different handler.
        loop {
            #[cfg(not(feature = "native-llvm"))]
            core::hint::spin_loop();
            #[cfg(feature = "native-llvm")]
            core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
        }
    }
}

/// Installs the ELF entry point and panic handler for the development supervisor.
/// The user function has type `fn(&Args<'_>)`. Returning from it halts the guest.
#[cfg(target_arch = "riscv32")]
#[macro_export]
macro_rules! entry {
    ($main:path) => {
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn _start(block: *const $crate::StartBlock) -> ! {
            if let Some(header) = unsafe { block.as_ref() } {
                if let Some(args) = unsafe { $crate::Args::from_start(header) } {
                    $main(&args);
                }
            }
            $crate::dev::halt()
        }
        #[panic_handler]
        fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
            let _ = $crate::dev::write(b"guest panic\n");
            $crate::dev::halt()
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::ptr::null;

    #[test]
    fn argv_preserves_arbitrary_bytes_and_bounds() {
        let strings = [
            b"app\0".as_ptr().cast(),
            b"\0".as_ptr().cast(),
            b"\xff\0".as_ptr().cast(),
            null(),
        ];
        let mut block = StartBlock {
            version: 1,
            argc: 3,
            argv: strings.as_ptr(),
            envp: null(),
        };
        let args = unsafe { Args::from_start(&block) }.unwrap();
        assert!(args.iter().eq([&b"app"[..], &b""[..], &b"\xff"[..]]));
        assert_eq!(args.get(3), None);
        block.argc = 0;
        assert!(unsafe { Args::from_start(&block) }.unwrap().is_empty());
        block.version = 2;
        assert!(unsafe { Args::from_start(&block) }.is_none());
    }
}
