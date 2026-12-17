//! DCPU-32 process entry adapter shared by the user programs.
use core::ffi::{c_char, CStr};
use dcpu32_guest::{Args, StartBlock};

pub struct Startup<'a> {
    args: Option<Args<'a>>,
    env: &'a [*const c_char],
}

impl<'a> Startup<'a> {
    /// # Safety
    /// The optional block, null-terminated pointer vectors and their strings
    /// must remain readable and immutable for 'a, as guaranteed by the loader.
    pub unsafe fn new(block: *const StartBlock) -> Option<Self> {
        let Some(block) = (unsafe { block.as_ref() }) else {
            // A direct boot task starts with A=0, without arguments.
            return Some(Self {
                args: None,
                env: &[],
            });
        };
        let args = unsafe { Args::from_start(block) }?;
        if block.envp.is_null() {
            return None;
        }
        let mut count = 0;
        while !unsafe { block.envp.add(count).read() }.is_null() {
            count += 1;
        }
        let env = unsafe { core::slice::from_raw_parts(block.envp, count) };
        Some(Self {
            args: Some(args),
            env,
        })
    }

    pub fn name(&self) -> Option<&'a [u8]> {
        self.args.as_ref()?.get(0)
    }

    pub fn operands(&self) -> impl Iterator<Item = &'a [u8]> + '_ {
        self.args.iter().flat_map(Args::iter).skip(1)
    }

    /// Return the value as a C string borrowed from the loader's environment.
    pub fn environment_value(&self, name: &CStr) -> Option<&'a CStr> {
        let name = name.to_bytes();
        self.env.iter().find_map(|&ptr| {
            let entry = unsafe { CStr::from_ptr(ptr) };
            entry.to_bytes().strip_prefix(name)?.strip_prefix(b"=")?;
            CStr::from_bytes_with_nul(&entry.to_bytes_with_nul()[name.len() + 1..]).ok()
        })
    }

    pub fn environment(&self) -> impl ExactSizeIterator<Item = &'a [u8]> + '_ {
        self.env
            .iter()
            .map(|&ptr| unsafe { CStr::from_ptr(ptr) }.to_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::ptr::null;

    #[test]
    fn startup_accepts_more_than_128_environment_entries() {
        let argv = [c"time".as_ptr(), null()];
        let mut environment = [c"KEY=value".as_ptr(); 141];
        environment[140] = null();
        let block = StartBlock {
            version: 1,
            argc: 1,
            argv: argv.as_ptr(),
            envp: environment.as_ptr(),
        };
        let startup = unsafe { Startup::new(&block) }.unwrap();
        assert_eq!(startup.environment().len(), 140);
        assert_eq!(startup.environment().last(), Some(b"KEY=value".as_slice()));
    }
}

/// Install the guest process entry point and panic handler.
/// Use `entry!(run; allocator)` to register the standard guest allocator.
#[cfg(not(target_arch = "aarch64"))]
#[macro_export]
macro_rules! entry {
    ($run:path; allocator $(, $report_panic:path)?) => {
        #[global_allocator]
        static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

        $crate::entry!($run $(, $report_panic)?);
    };
    ($run:path $(, $report_panic:path)?) => {
        #[no_mangle]
        unsafe extern "C" fn _start(block: *const dcpu32_guest::StartBlock) -> ! {
            let Some(startup) = (unsafe { $crate::startup::Startup::new(block) }) else {
                dcpu32_user::exit(126);
            };
            if let Some(block) = unsafe { block.as_ref() } {
                // Rust entry points share libc's process environment with C callers.
                unsafe { dcpu32_user::ffi::environ = block.envp.cast_mut().cast() };
            }
            dcpu32_user::exit($run(&startup))
        }

        #[panic_handler]
        fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
            $($report_panic(_info);)?
            dcpu32_user::exit(125)
        }
    };
}

/// Each tablet executable has private data and returns to the EL0 console.
#[cfg(target_arch = "aarch64")]
#[macro_export]
macro_rules! entry {
    ($run:path; allocator) => {
        #[global_allocator]
        static HEAP: dcpu32_user::allocator::tablet::TabletAllocator =
            unsafe { dcpu32_user::allocator::tablet::TabletAllocator::new() };
        #[panic_handler]
        fn panic(_: &core::panic::PanicInfo) -> ! {
            unsafe { core::arch::asm!("svc #2", options(noreturn)) }
        }

        #[no_mangle]
        #[link_section = ".entry"]
        unsafe extern "C" fn app_main(
            bytes: *const u8,
            len: usize,
            env: *const $crate::tablet::Environment,
            port: dcpu32_user::console_requests::BufferPort,
        ) -> i32 {
            unsafe { dcpu32_user::console_requests::use_port(port) };
            let line = unsafe { core::slice::from_raw_parts(bytes, len) };
            $crate::tablet::run(line, unsafe { &*env }, $run).unwrap_or(-1)
        }
    };
}
