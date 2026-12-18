#![no_std]
#![no_main]
extern crate alloc;
#[path = "../bin/common/lines.rs"]
#[allow(dead_code)]
mod lines;
use alloc::{
    boxed::Box,
    collections::BTreeMap,
    string::{String, ToString},
    vec::Vec,
};
use dcpu32_programs::{
    awk::{Host, Program, Result},
    io::{check_tablet_path, diagnostic, input, write_all},
    startup::Startup,
};
use dcpu32_user as os;
use lines::LineReader;
dcpu32_programs::entry!(run; allocator);

const IO: &str = "file or pipe error";
const USAGE: &str = "usage: awk [-F sep] [-v name=value] [-f file | program] [file ...]";
struct Reader {
    fd: i32,
    child: Option<i32>,
    lines: Box<LineReader>,
}
struct Guest<'a, 'b> {
    start: &'a Startup<'b>,
    readers: BTreeMap<(String, bool), Reader>,
    writers: BTreeMap<String, i32>,
}

fn command(start: &Startup<'_>, cmd: &str) -> Result<(i32, i32)> {
    let (r, w) = os::pipe().map_err(|_| IO)?;
    match os::fork() {
        Ok(0) => {
            let _ = os::close(r);
            if os::dup2(w, 1).is_err() {
                os::exit(126);
            }
            let _ = os::close(w);
            let path = start.environment().find_map(|s| s.strip_prefix(b"PATH="));
            let _ = os::execvp_iter(
                b"sh",
                path,
                [b"sh".as_slice(), b"-c", cmd.as_bytes()],
                start.environment(),
            );
            os::exit(127);
        }
        Ok(child) => {
            let _ = os::close(w);
            Ok((r, child))
        }
        Err(_) => {
            let _ = os::close(r);
            let _ = os::close(w);
            Err("cannot fork")
        }
    }
}

fn finish(reader: Reader) -> Result<i32> {
    let closed = os::close(reader.fd);
    let mut code = 0;
    if let Some(child) = reader.child {
        loop {
            match os::waitpid(child, 0) {
                Ok((_, status)) => {
                    code = if status & 127 == 0 {
                        status >> 8
                    } else {
                        128 + (status & 127)
                    };
                    break;
                }
                Err(os::EINTR) => continue,
                Err(_) => return Err("waitpid failed"),
            }
        }
    }
    closed.map(|_| code).map_err(|_| IO)
}

impl Host for Guest<'_, '_> {
    fn print(&mut self, output: Option<(&str, bool)>, text: &str) -> Result<()> {
        let fd = if let Some((name, append)) = output {
            if let Some(&fd) = self.writers.get(name) {
                fd
            } else {
                check_tablet_path(name.as_bytes()).map_err(|_| IO)?;
                let flags = os::O_WRONLY
                    | os::O_CREAT
                    | os::O_CLOEXEC
                    | os::O_NOFOLLOW
                    | os::O_NONBLOCK
                    | if append { os::O_APPEND } else { os::O_TRUNC };
                let fd = os::open_mode(name.as_bytes(), flags, 0o666).map_err(|_| IO)?;
                self.writers.insert(name.to_string(), fd);
                fd
            }
        } else {
            1
        };
        write_all(fd, text.as_bytes()).map_err(|_| IO)
    }
    fn getline(&mut self, name: &str, pipe: bool) -> Result<Option<String>> {
        let key = (name.to_string(), pipe);
        if !self.readers.contains_key(&key) {
            let (fd, child) = if pipe {
                let (fd, pid) = command(self.start, name)?;
                (fd, Some(pid))
            } else {
                check_tablet_path(name.as_bytes()).map_err(|_| IO)?;
                (
                    os::open(
                        name.as_bytes(),
                        os::O_RDONLY | os::O_NOFOLLOW | os::O_NONBLOCK | os::O_CLOEXEC,
                    )
                    .map_err(|_| IO)?,
                    None,
                )
            };
            self.readers.insert(
                key.clone(),
                Reader {
                    fd,
                    child,
                    lines: Box::new(LineReader::new()),
                },
            );
        }
        let reader = self.readers.get_mut(&key).unwrap();
        reader
            .lines
            .next(reader.fd)
            .map_err(|_| IO)?
            .map(|s| utf8(s).map(String::from))
            .transpose()
    }
    fn close(&mut self, name: &str) -> Result<i32> {
        let mut status = -1;
        if let Some(fd) = self.writers.remove(name) {
            os::close(fd).map_err(|_| IO)?;
            status = 0;
        }
        for pipe in [false, true] {
            if let Some(reader) = self.readers.remove(&(name.to_string(), pipe)) {
                status = finish(reader)?;
            }
        }
        Ok(status)
    }
}
fn utf8(data: &[u8]) -> Result<&str> {
    core::str::from_utf8(data).map_err(|_| "invalid UTF-8")
}
fn source(path: &[u8]) -> Result<String> {
    input(path, |fd| {
        let mut data = Vec::new();
        let mut buf = [0; 1024];
        loop {
            let n = os::read(fd, &mut buf)?;
            if n == 0 {
                break;
            }
            if data.len() + n > 32768 {
                return Err(os::EOVERFLOW);
            }
            data.extend(&buf[..n]);
        }
        String::from_utf8(data).map_err(|_| os::EINVAL)
    })
    .map_err(|_| "cannot read awk program")
}

fn file(host: &mut Guest<'_, '_>, p: &mut Program, name: &str) -> Result<bool> {
    p.file(name);
    input(name.as_bytes(), |fd| {
        let mut lines = LineReader::new();
        while let Some(bytes) = lines.next(fd)? {
            match utf8(bytes).and_then(|line| p.record(line, host)) {
                Ok(true) => (),
                other => return Ok(other),
            }
        }
        Ok(Ok(true))
    })
    .map_err(|_| IO)?
}

fn run_program(host: &mut Guest<'_, '_>) -> Result<i32> {
    let start = host.start;
    let mut args = start.operands().peekable();
    let mut vars = Vec::new();
    let mut script = None;
    while let Some(opt) = args.next_if(|o| o.len() > 1 && o.starts_with(b"-")) {
        if opt == b"--" {
            break;
        }
        let val = if opt.len() == 2 {
            args.next().ok_or(USAGE)?
        } else {
            &opt[2..]
        };
        match opt[1] {
            b'F' => vars.push(("FS", utf8(val)?)),
            b'v' => vars.push(utf8(val)?.split_once('=').ok_or(USAGE)?),
            b'f' => {
                let text = script.get_or_insert_with(String::new);
                text.push_str(&source(val)?);
                text.push('\n');
            }
            _ => return Err(USAGE),
        }
    }
    let script = match script {
        Some(s) => s,
        None => utf8(args.next().ok_or(USAGE)?)?.to_string(),
    };
    let mut p = Program::new(&script)?;
    for (name, value) in vars {
        p.assign(name, value)?;
    }
    if p.begin(host)? {
        let mut files = false;
        for arg in args {
            let path = utf8(arg)?;
            if let Some((name, value)) = path.split_once('=') {
                if !name.contains('/') {
                    p.assign(name, value)?;
                    continue;
                }
            }
            files = true;
            if !file(host, &mut p, path)? {
                break;
            }
        }
        if !files {
            file(host, &mut p, "-")?;
        }
    }
    p.end(host)
}
fn run(start: &Startup<'_>) -> i32 {
    let mut host = Guest {
        start,
        readers: BTreeMap::new(),
        writers: BTreeMap::new(),
    };
    let mut result = run_program(&mut host);
    for (_, fd) in host.writers {
        if os::close(fd).is_err() {
            result = Err(IO);
        }
    }
    for (_, reader) in host.readers {
        if finish(reader).is_err() {
            result = Err(IO);
        }
    }
    match result {
        Ok(status) => status,
        Err(msg) => {
            diagnostic(b"awk", b"", msg.as_bytes());
            2
        }
    }
}
