//! Start one independently linked ARM64 executable with the common guest ABI.
use crate::startup::Startup;
use core::ptr;
use dcpu32_guest::StartBlock;

pub use dcpu32_user::ffi::Environment;
pub const COMMAND_BYTES: usize = 96;

type Command = fn(&Startup<'_>) -> i32;

pub fn run(line: &[u8], env: &Environment, command: Command) -> Option<i32> {
    if let Some(args) = line.strip_prefix(&[0]) {
        return Some(run_exec(args, command).unwrap_or(126));
    }
    if matches!(line, b"ls" | b"ls /tmp" | b"ls /data" | b"uname") {
        return None;
    }
    let Some(at) = line.windows(3).rposition(|s| s == b" < ") else {
        return env
            .with(|envp| invoke(line, envp, command))
            .unwrap_or(Some(126));
    };
    let path = &line[at + 3..];
    if !matches!(
        line.split(|&b| b == b' ').next()?,
        b"tr"
            | b"bc"
            | b"m4"
            | b"awk"
            | b"lex"
            | b"yacc"
            | b"tee"
            | b"wc"
            | b"cat"
            | b"grep"
            | b"sort"
            | b"sed"
            | b"dd"
            | b"iconv"
            | b"pr"
            | b"tail"
            | b"head"
            | b"cut"
            | b"xargs"
            | b"uniq"
    ) {
        return env
            .with(|envp| invoke(line, envp, command))
            .unwrap_or(Some(126));
    }
    use dcpu32_user::{
        close, dup, dup2, fstat,
        stat::{S_IFMT, S_IFREG},
    };
    let result = crate::io::input(path, |fd| {
        if fd == 0 || fstat(fd)?.st_mode & S_IFMT != S_IFREG {
            return Err(dcpu32_user::EINVAL);
        }
        let saved = dup(0)?;
        let result = dup2(fd, 0).and_then(|_| {
            let code = env
                .with(|envp| invoke(&line[..at], envp, command))
                .unwrap_or(Some(126));
            dup2(saved, 0)?;
            Ok(code)
        });
        close(saved)?;
        result
    });
    result.unwrap_or(Some(126))
}

fn invoke(line: &[u8], envp: *const *const core::ffi::c_char, command: Command) -> Option<i32> {
    let mut storage = [0u8; COMMAND_BYTES + 1];
    if line.len() >= storage.len() || line.contains(&0) {
        return None;
    }
    let mut argv = [ptr::null(); COMMAND_BYTES.div_ceil(2) + 1];
    let mut argc = 0;
    // The monitor submits a raw command line. Keep shell syntax intact
    // after "sh -c ". Counted execve arguments bypass this adapter.
    const SCRIPT: &[u8] = b"sh -c ";
    let script = line.starts_with(SCRIPT);
    for (i, &byte) in line.iter().enumerate() {
        if (script && i >= SCRIPT.len()) || !byte.is_ascii_whitespace() {
            if i == 0 || storage[i - 1] == 0 {
                argv[argc] = storage.as_ptr().wrapping_add(i).cast();
                argc += 1;
            }
            storage[i] = byte;
        }
    }
    let block = StartBlock {
        version: 1,
        argc: argc as u32,
        argv: argv.as_ptr(),
        envp,
    };
    // All strings and both vectors are NUL-terminated and live through dispatch.
    let start = unsafe { Startup::new(&block) }?;
    // Keep the console's short "cat name" form as a /tmp shortcut.
    if matches!(start.name()?, b"cat" | b"rm")
        && start
            .operands()
            .next()
            .is_some_and(|s| !s.starts_with(b"/") && !s.starts_with(b"-"))
    {
        return None;
    }
    if matches!(start.name()?, b"mkdir" | b"mkfifo" | b"ln") {
        let mask = dcpu32_user::current_umask().ok()?;
        let status = Some(command(&start));
        dcpu32_user::umask(mask).ok()?;
        return status;
    }
    Some(command(&start))
}

fn run_exec(args: &[u8], command: Command) -> Option<i32> {
    let argc = u16::from_le_bytes(args.get(..2)?.try_into().ok()?) as usize;
    let envc = u16::from_le_bytes(args.get(2..4)?.try_into().ok()?) as usize;
    let mut pointers = [ptr::null(); dcpu32_user::console_requests::EXEC_BYTES + 2];
    let mut strings = &args[4..];
    for i in 0..argc + envc {
        let n = strings.iter().position(|&b| b == 0)?;
        *pointers.get_mut(i + usize::from(i >= argc))? = strings.as_ptr().cast();
        strings = &strings[n + 1..];
    }
    if !strings.is_empty() {
        return None;
    }
    let block = StartBlock {
        version: 1,
        argc: argc as u32,
        argv: pointers.as_ptr(),
        envp: pointers.get(argc + 1..)?.as_ptr(),
    };
    unsafe {
        Environment::with_vectors(block.envp, |_| {
            Startup::new(&block).map(|start| command(&start))
        })
        .ok()?
    }
}
