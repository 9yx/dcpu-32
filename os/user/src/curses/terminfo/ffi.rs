use core::{
    ffi::{c_char, c_int, c_long, CStr}, mem::size_of, ptr, slice,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};

use crate::{
    client::read_uncancellable,
    ffi::{calloc, free, malloc, secure_getenv},
    stat::{S_IFMT, S_IFREG},
    termios::{Termios, TCSANOW},
    EINTR, O_CLOEXEC, O_NOCTTY, O_NONBLOCK, O_RDONLY, PATH_MAX,
};

use super::{entry::{Layout, MAX_ENTRY}, names, padding, parameter::{self, Value}};
use super::super::input::KeyMap;

const SYSTEM_DIRECTORY: &[u8] = b"/usr/share/terminfo";
const TERMINAL_NAME_CAPACITY: usize = 128;
static USE_ENV: AtomicBool = AtomicBool::new(true);

struct FileEntry {
    bytes: *mut u8,
    size: usize,
    layout: Layout,
}

impl FileEntry {
    fn bytes(&self) -> &[u8] {
        unsafe { slice::from_raw_parts(self.bytes, self.size) }
    }
}

impl Drop for FileEntry {
    fn drop(&mut self) {
        unsafe { free(self.bytes.cast()) };
    }
}

enum Description {
    File(FileEntry),
    Vt510,
    Dumb,
}

#[derive(Clone, Copy)]
pub(crate) enum SavedMode {
    Program,
    Shell,
}

pub struct Terminal {
    description: Description,
    name: [u8; TERMINAL_NAME_CAPACITY],
    parameters: [i32; 26],
    output_fd: c_int,
    dimensions: Option<(u16, u16)>,
    filtered: bool,
    modes: [Option<Termios>; 2],
    next_loaded: *mut Terminal,
}

impl Terminal {
    fn new(description: Description, name: &[u8], output_fd: c_int) -> Self {
        let mut stored_name = [0; TERMINAL_NAME_CAPACITY];
        stored_name[..name.len()].copy_from_slice(name);
        Self {
            description, name: stored_name, parameters: [0; 26], output_fd,
            dimensions: None, filtered: false, modes: [None; 2], next_loaded: ptr::null_mut(),
        }
    }

    pub(crate) fn name(&self) -> &[u8] {
        &self.name
    }

    pub(crate) fn long_name(&self) -> &[u8] {
        match &self.description {
            Description::File(file) => {
                let names = file.layout.names(file.bytes());
                names.rsplit(|&byte| byte == b'|').next().unwrap_or(names)
            }
            Description::Vt510 => b"DEC VT510\0",
            Description::Dumb => b"Dumb terminal\0",
        }
    }

    pub(crate) fn output_baud(&self) -> Option<u32> {
        output_baud(self.output_fd)
    }

    pub(crate) fn output_fd(&self) -> c_int {
        self.output_fd
    }

    pub(crate) fn save_mode(&mut self, mode: SavedMode) -> bool {
        let Ok(attrs) = crate::tcgetattr(self.output_fd) else { return false };
        self.modes[mode as usize] = Some(attrs);
        true
    }

    pub(crate) fn restore_mode(&self, mode: SavedMode) -> bool {
        self.modes[mode as usize]
            .is_some_and(|attrs| crate::tcsetattr(self.output_fd, TCSANOW, &attrs).is_ok())
    }

    pub(crate) fn retain_state(&mut self, previous: &Self) {
        self.dimensions = previous.dimensions;
        self.filtered = previous.filtered;
        self.parameters = previous.parameters;
        self.modes = previous.modes;
        self.next_loaded = previous.next_loaded;
    }

    pub(crate) fn restore_restarted_mode(&mut self) -> Result<(), u32> {
        if let (Ok(current), Some(program)) =
            (crate::tcgetattr(self.output_fd), self.modes[SavedMode::Program as usize])
        {
            let program = Termios { c_cflag: current.c_cflag, ..program };
            crate::tcsetattr(self.output_fd, TCSANOW, &program)?;
            for mode in self.modes.iter_mut().flatten() {
                mode.c_cflag = current.c_cflag;
            }
        }
        Ok(())
    }

    fn flag(&self, code: &[u8], index: usize) -> bool {
        match &self.description {
            Description::File(file) => file.layout.flag(file.bytes(), index),
            Description::Vt510 => code == b"am",
            Description::Dumb => false,
        }
    }

    fn number(&self, code: &[u8], index: usize) -> Option<i32> {
        if let Some((rows, cols)) = self.dimensions {
            match code {
                b"lines" => return Some(i32::from(rows)),
                b"cols" => return Some(i32::from(cols)),
                _ => {}
            }
        }
        match &self.description {
            Description::File(file) => file.layout.number(file.bytes(), index),
            Description::Vt510 => match code {
                b"cols" => Some(80),
                b"lines" => Some(24),
                b"it" => Some(8),
                _ => None,
            },
            Description::Dumb => None,
        }
    }

    fn string(&self, code: &[u8], index: usize) -> Option<&[u8]> {
        let (code, index) = self.string_key(code, index)?;
        Self::string_in(&self.description, code, index)
    }

    fn string_key<'a>(&self, code: &'a [u8], index: usize) -> Option<(&'a [u8], usize)> {
        if self.filtered {
            match code {
                b"clear" | b"cud" | b"cud1" | b"cup" | b"cuu" | b"cuu1" | b"vpa" => return None,
                b"ed" if self.boolean_capability(b"bce") => return None,
                b"home" => return Some((b"cr", 2)),
                _ => {}
            }
        }
        Some((code, index))
    }

    fn string_in<'a>(description: &'a Description, code: &[u8], index: usize) -> Option<&'a [u8]> {
        match description {
            Description::File(file) => file.layout.string(file.bytes(), index),
            Description::Dumb => (code == b"cr").then_some(b"\r\0"),
            Description::Vt510 => Some(match code {
                b"bel" => b"\x07\0",
                b"cr" => b"\r\0",
                b"clear" => b"\x1b[H\x1b[2J\0",
                b"is2" => b"\x1b[!p\x1b[?7h\0",
                b"rs2" => b"\x1b[!p\x1b[?7h\x1b[H\x1b[2J\0",
                b"cup" => b"\x1b[%i%p1%d;%p2%dH\0",
                b"el" => b"\x1b[K\0",
                b"home" => b"\x1b[H\0",
                b"hpa" => b"\x1b[%i%p1%dG\0",
                b"civis" => b"\x1b[?25l\0",
                b"cnorm" => b"\x1b[?25h\0",
                b"smkx" => b"\x1b[?1h\x1b=\0",
                b"rmkx" => b"\x1b[?1l\x1b>\0",
                b"sgr0" => b"\x1b[0m\0",
                b"bold" => b"\x1b[1m\0",
                b"rev" => b"\x1b[7m\0",
                b"smul" => b"\x1b[4m\0",
                b"rmul" => b"\x1b[24m\0",
                b"kcuu1" => b"\x1bOA\0",
                b"kcud1" => b"\x1bOB\0",
                b"kcuf1" => b"\x1bOC\0",
                b"kcub1" => b"\x1bOD\0",
                b"khome" => b"\x1b[1~\0",
                b"kich1" => b"\x1b[2~\0",
                b"kdch1" => b"\x1b[3~\0",
                b"kend" => b"\x1b[4~\0",
                b"kpp" => b"\x1b[5~\0",
                b"knp" => b"\x1b[6~\0",
                _ => return None,
            }),
        }
    }

    /// Open a terminal description for a Rust guest program using its startup environment.
    pub fn open<'a>(
        name: &[u8], output_fd: c_int, mut startup_env: impl FnMut(&CStr) -> Option<&'a [u8]>,
    ) -> Result<Self, c_int> {
        let trusted = crate::client::startup_ids_match() == Ok(true);
        find(name, output_fd, |key| if trusted { startup_env(key) } else { None })
    }

    pub(crate) unsafe fn load(term: Option<&CStr>, output_fd: c_int) -> Result<Self, c_int> {
        let term = term.map(CStr::to_bytes)
            .or_else(|| unsafe { environment(c"TERM") })
            .unwrap_or(b"vt510");
        let mut terminal = find(term, output_fd, |key| unsafe { environment(key) })?;
        if terminal.flag(b"hc", 7) {
            return Err(1);
        }
        if terminal.flag(b"gn", 6) {
            return Err(0);
        }
        terminal.dimensions = Some(unsafe { terminal.resolve_dimensions() });
        Ok(terminal)
    }

    pub(crate) fn dimensions(&self) -> (usize, usize) {
        let (rows, cols) = self.dimensions.unwrap_or((24, 80));
        (usize::from(rows), usize::from(cols))
    }

    pub(crate) fn filter(&mut self) {
        self.filtered = true;
        if let Some((rows, _)) = &mut self.dimensions {
            *rows = 1;
        }
    }

    pub(crate) fn is_filtered(&self) -> bool {
        self.filtered
    }

    unsafe fn resolve_dimensions(&self) -> (u16, u16) {
        let from_database = |code: &[u8], default: u16| {
            self.numeric_capability(code).and_then(|value| u16::try_from(value).ok())
                .filter(|&value| value != 0).unwrap_or(default)
        };
        let rows = from_database(b"lines", 24);
        let cols = from_database(b"cols", 80);
        if !USE_ENV.load(Relaxed) {
            return (rows, cols);
        }
        let size = crate::tcgetwinsize(self.output_fd).ok();
        let dimension = |key: &CStr, tty: Option<u16>, database: u16| {
            unsafe { environment(key) }.and_then(|bytes| {
                if !bytes.iter().all(u8::is_ascii_digit) {
                    return None;
                }
                core::str::from_utf8(bytes).ok()?.parse::<u16>().ok().filter(|&value| value != 0)
            }).or(tty.filter(|&value| value != 0)).unwrap_or(database)
        };
        (dimension(c"LINES", size.map(|size| size.ws_row), rows),
         dimension(c"COLUMNS", size.map(|size| size.ws_col), cols))
    }

    pub fn capability(&self, code: &[u8]) -> Option<&[u8]> {
        let index = names::STRINGS.iter().position(|&name| name == code)?;
        self.string(code, index)?.strip_suffix(&[0])
    }

    pub(crate) fn numeric_capability(&self, code: &[u8]) -> Option<i32> {
        let index = names::NUMBERS.iter().position(|&name| name == code)?;
        self.number(code, index)
    }

    pub(crate) fn boolean_capability(&self, code: &[u8]) -> bool {
        names::FLAGS.iter().position(|&name| name == code).is_some_and(|index| self.flag(code, index))
    }

    pub(crate) fn expand_capability(
        &mut self, code: &[u8], arguments: [i32; 9], output: &mut [u8],
    ) -> Option<usize> {
        let index = names::STRINGS.iter().position(|&name| name == code)?;
        let (code, index) = self.string_key(code, index)?;
        let capability = Self::string_in(&self.description, code, index)?.strip_suffix(&[0])?;
        parameter::expand(capability, arguments, &mut self.parameters, output)
    }

    pub(crate) fn expand_label(&mut self, number: i32, text: &[u8], output: &mut [u8]) -> Option<usize> {
        let index = names::STRINGS.iter().position(|&name| name == b"pln")?;
        let capability = Self::string_in(&self.description, b"pln", index)?.strip_suffix(&[0])?;
        let mut arguments = [Value::Number(0); 9];
        arguments[0] = Value::Number(number);
        arguments[1] = Value::Text(text);
        parameter::expand_values(capability, arguments, &mut self.parameters, output)
    }

    pub(crate) fn key_map(&self) -> Option<KeyMap> {
        let Description::File(file) = &self.description else { return None };
        Some(KeyMap::from_capabilities(names::STRINGS, |index| {
            file.layout.string(file.bytes(), index)?.strip_suffix(&[0])
        }))
    }

    pub(crate) fn validates_cursor(&self, output: &mut [u8]) -> bool {
        self.capability(b"cup").is_some_and(|cup| {
            parameter::expand(cup, [0; 9], &mut [0; 26], output).is_some_and(|length| length != 0)
        })
    }

    pub(crate) fn cursor(&mut self, row: i32, col: i32, output: &mut [u8]) -> Option<usize> {
        if self.filtered {
            if row != 0 {
                return None;
            }
            if col == 0 {
                let home = self.capability(b"home")?;
                output.get_mut(..home.len())?.copy_from_slice(home);
                return Some(home.len());
            }
            return self.expand_capability(b"hpa", [col, 0, 0, 0, 0, 0, 0, 0, 0], output);
        }
        let cup = Self::string_in(&self.description, b"cup", 10)?.strip_suffix(&[0])?;
        parameter::expand(cup, [row, col, 0, 0, 0, 0, 0, 0, 0], &mut self.parameters, output)
    }

    /// Send a string capability through the caller's output port, honoring padding.
    pub fn emit(&self, code: &[u8], affected_lines: u32, mut write: impl FnMut(&[u8]) -> Result<(), u32>) -> Result<(), u32> {
        let Some(sequence) = self.capability(code) else {
            return Ok(());
        };
        let mut delay = Delay::new(Some(self));
        for part in padding::parts(sequence, affected_lines) {
            match part {
                padding::Part::Bytes(bytes) => write(bytes)?,
                padding::Part::Delay { micros, mandatory } => {
                    if delay.required(micros, mandatory) {
                        Delay::sleep(u64::from(micros))?;
                    }
                }
            }
        }
        Ok(())
    }

}

// As with the Curses screen, callers serialize changes to the current terminal.
#[no_mangle]
pub static mut cur_term: *mut Terminal = ptr::null_mut();
static mut LOADED_TERMINALS: *mut Terminal = ptr::null_mut();

#[no_mangle]
pub extern "C" fn use_env(enabled: bool) {
    USE_ENV.store(enabled, Relaxed);
}

unsafe fn environment(name: &CStr) -> Option<&'static [u8]> {
    let value = unsafe { secure_getenv(name.as_ptr()) };
    (!value.is_null()).then(|| unsafe { CStr::from_ptr(value) }.to_bytes())
}

fn terminal_name(name: &[u8]) -> bool {
    name.first().is_some_and(u8::is_ascii_alphanumeric) && name.len() < TERMINAL_NAME_CAPACITY
        && name.iter().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'+' | b'_' | b'.'))
}

fn load_file(path: &[u8]) -> Option<FileEntry> {
    let fd = crate::open(path, O_RDONLY | O_NONBLOCK | O_CLOEXEC | O_NOCTTY).ok()?;
    let result = read_entry(fd);
    let _ = crate::close(fd);
    result
}

fn read_entry(fd: c_int) -> Option<FileEntry> {
    let stat = crate::fstat(fd).ok()?;
    let size = usize::try_from(stat.st_size).ok()?;
    if stat.st_mode & S_IFMT != S_IFREG || !(12..=MAX_ENTRY).contains(&size) {
        return None;
    }
    let bytes = calloc(size, 1).cast::<u8>();
    if bytes.is_null() {
        return None;
    }
    let buffer = unsafe { slice::from_raw_parts_mut(bytes, size) };
    if let Some(layout) = fill(fd, buffer).and_then(|()| Layout::parse(buffer)) {
        return Some(FileEntry { bytes, size, layout });
    }
    unsafe { free(bytes.cast()) };
    None
}

fn fill(fd: c_int, mut bytes: &mut [u8]) -> Option<()> {
    while !bytes.is_empty() {
        match read_uncancellable(fd, bytes) {
            Ok(0) => return None,
            Ok(count) => bytes = &mut bytes[count..],
            Err(EINTR) => continue,
            Err(_) => return None,
        }
    }
    Some(())
}

fn in_directory(directory: &[u8], name: &[u8]) -> Option<FileEntry> {
    if directory.is_empty() {
        return None;
    }
    let mut path = [0; PATH_MAX - 1];
    let begin = directory.len();
    let hex = b"0123456789abcdef";
    let first = name[0];
    let encoded = [hex[usize::from(first >> 4)], hex[usize::from(first & 15)]];
    for component in [&name[..1], &encoded[..]] {
        let start = begin.checked_add(component.len() + 2)?;
        let end = start.checked_add(name.len())?;
        let path = path.get_mut(..end)?;
        path[..begin].copy_from_slice(directory);
        path[begin] = b'/';
        path[begin + 1..start - 1].copy_from_slice(component);
        path[start - 1] = b'/';
        path[start..].copy_from_slice(name);
        if let Some(entry) = load_file(path) {
            return Some(entry);
        }
    }
    None
}

fn find<'a>(name: &[u8], output_fd: c_int, mut environment: impl FnMut(&CStr) -> Option<&'a [u8]>) -> Result<Terminal, c_int> {
    if !terminal_name(name) {
        return Err(0);
    }
    let override_dir = environment(c"TERMINFO").filter(|dir| !dir.is_empty());
    let home = environment(c"HOME").filter(|home| !home.is_empty());
    let mut local = [0; PATH_MAX - 1];
    let home_dir = home.and_then(|home| {
        let suffix = b"/.terminfo";
        let local = local.get_mut(..home.len().checked_add(suffix.len())?)?;
        local[..home.len()].copy_from_slice(home);
        local[home.len()..].copy_from_slice(suffix);
        Some(&*local)
    });
    let overrides = environment(c"TERMINFO_DIRS");
    let directories = override_dir.into_iter()
        .chain(home_dir)
        .chain(overrides.into_iter().flat_map(|dirs| dirs.split(|&byte| byte == b':'))
            .map(|dir| if dir.is_empty() { SYSTEM_DIRECTORY } else { dir }))
        .chain([SYSTEM_DIRECTORY, b"/lib/terminfo".as_slice()]);
    let mut database_exists = false;
    for directory in directories {
        if let Some(file) = in_directory(directory, name) {
            return Ok(Terminal::new(Description::File(file), name, output_fd));
        }
        database_exists |= crate::stat(directory).is_ok_and(|stat| {
            stat.st_mode & S_IFMT == crate::stat::S_IFDIR
        });
    }
    let description = match name {
        b"vt510" | b"xterm" | b"xterm-256color" => Description::Vt510,
        b"dumb" => Description::Dumb,
        _ => return Err(if database_exists { 0 } else { -1 }),
    };
    Ok(Terminal::new(description, name, output_fd))
}

#[no_mangle]
pub unsafe extern "C" fn setupterm(term: *const c_char, filedes: c_int, errret: *mut c_int) -> c_int {
    let term = (!term.is_null()).then(|| unsafe { CStr::from_ptr(term) });
    let result = unsafe { Terminal::load(term, filedes) };
    let result = result.and_then(|mut terminal| {
        let address = malloc(size_of::<Terminal>()).cast::<Terminal>();
        if address.is_null() {
            return Err(-1);
        }
        terminal.modes = [crate::tcgetattr(filedes).ok(); 2];
        unsafe {
            terminal.next_loaded = LOADED_TERMINALS;
            address.write(terminal);
            LOADED_TERMINALS = address;
            cur_term = address;
        }
        Ok(())
    });
    unsafe { terminal_status(result, errret, b"setupterm: terminal description unavailable\n") }
}

pub(crate) unsafe fn terminal_status(result: Result<(), c_int>, errret: *mut c_int, diagnostic: &[u8]) -> c_int {
    if let Some(errret) = unsafe { errret.as_mut() } {
        *errret = result.err().unwrap_or(1);
    } else if result.is_err() {
        let _ = crate::write(2, diagnostic);
        crate::exit(1);
    }
    if result.is_ok() { 0 } else { -1 }
}

#[no_mangle]
pub unsafe extern "C" fn set_curterm(terminal: *mut Terminal) -> *mut Terminal {
    unsafe { ptr::replace(ptr::addr_of_mut!(cur_term), terminal) }
}

#[no_mangle]
pub unsafe extern "C" fn del_curterm(terminal: *mut Terminal) -> c_int {
    if terminal.is_null() {
        return -1;
    }
    unsafe {
        let mut link = ptr::addr_of_mut!(LOADED_TERMINALS);
        while !(*link).is_null() && *link != terminal {
            link = ptr::addr_of_mut!((**link).next_loaded);
        }
        if (*link).is_null() {
            return -1;
        }
        *link = (*terminal).next_loaded;
        if terminal == cur_term {
            cur_term = ptr::null_mut();
        }
        ptr::drop_in_place(terminal);
        free(terminal.cast());
    }
    0
}

unsafe fn lookup(code: *const c_char, names: &[&[u8]]) -> Option<(&'static [u8], usize)> {
    if code.is_null() {
        return None;
    }
    let code = unsafe { CStr::from_ptr(code) }.to_bytes();
    Some((code, names.iter().position(|&name| name == code)?))
}

#[no_mangle]
pub unsafe extern "C" fn tigetflag(code: *const c_char) -> c_int {
    let Some((code, index)) = (unsafe { lookup(code, names::FLAGS) }) else {
        return -1;
    };
    unsafe { cur_term.as_ref() }.map_or(-1, |term| c_int::from(term.flag(code, index)))
}

#[no_mangle]
pub unsafe extern "C" fn tigetnum(code: *const c_char) -> c_int {
    let Some((code, index)) = (unsafe { lookup(code, names::NUMBERS) }) else {
        return -2;
    };
    unsafe { cur_term.as_ref() }.map_or(-2, |term| term.number(code, index).unwrap_or(-1))
}

#[no_mangle]
pub unsafe extern "C" fn tigetstr(code: *const c_char) -> *mut c_char {
    let Some((code, index)) = (unsafe { lookup(code, names::STRINGS) }) else {
        return usize::MAX as *mut c_char;
    };
    let Some(term) = (unsafe { cur_term.as_ref() }) else {
        return usize::MAX as *mut c_char;
    };
    term.string(code, index).map_or(ptr::null_mut(), |bytes| bytes.as_ptr().cast_mut().cast())
}

const PARAMETER_OUTPUT_SIZE: usize = 4096;
static mut PARAMETER_OUTPUT: [u8; PARAMETER_OUTPUT_SIZE] = [0; PARAMETER_OUTPUT_SIZE];
static mut PARAMETER_VARIABLES: [i32; 26] = [0; 26];

unsafe fn capability_string<'a>(address: *const c_char) -> Option<&'a [u8]> {
    if address.is_null() || address.addr() == usize::MAX {
        return None;
    }
    Some(unsafe { CStr::from_ptr(address) }.to_bytes())
}

// The caller must serialize access to descriptors installed through setupterm.
unsafe fn description_containing(format: &[u8]) -> Option<&FileEntry> {
    let mut address = unsafe { LOADED_TERMINALS };
    while let Some(terminal) = unsafe { address.as_ref() } {
        if let Description::File(file) = &terminal.description {
            if file.bytes().as_ptr_range().contains(&format.as_ptr()) {
                return Some(file);
            }
        }
        address = terminal.next_loaded;
    }
    None
}

unsafe fn parameter_types(input: &[u8]) -> Option<(usize, u16)> {
    let (count, inferred) = parameter::arguments(input)?;
    let Some(file) = (unsafe { description_containing(input) }) else {
        return Some((count, inferred));
    };

    // A terminal database can supply format bytes but cannot declare pointers
    // for a capability whose callers pass integers.
    const STRING_CAPABILITIES: [(usize, usize, u16); 5] = [
        (115, 2, 0b010), // pfkey
        (116, 2, 0b010), // pfloc
        (117, 2, 0b010), // pfx
        (147, 2, 0b010), // pln
        (361, 3, 0b110), // pfxl
    ];
    let matches_format = |index| file.layout.string(file.bytes(), index)
        .is_some_and(|format| format.as_ptr() == input.as_ptr());
    let Some((_, maximum, mask)) = STRING_CAPABILITIES.into_iter()
        .find(|&(index, _, _)| matches_format(index))
    else {
        return (inferred == 0).then_some((count, 0));
    };
    let used = (1 << count) - 1;
    let strings = mask & used;
    if count > maximum || inferred & !strings != 0 {
        return None;
    }

    // Compiled databases may share an offset between capabilities. Validate
    // their types before reading any C pointer arguments.
    if strings != 0 && (0..names::STRINGS.len()).any(|index| {
        matches_format(index) && !STRING_CAPABILITIES.iter().any(|&(candidate, maximum, mask)| {
            index == candidate && count <= maximum && mask & used == strings
        })
    }) {
        return None;
    }
    Some((count, strings))
}

unsafe fn text_parameter<'a>(address: *const c_char) -> Option<Value<'a>> {
    if address.is_null() {
        return Some(Value::Text(b""));
    }
    unsafe { capability_string(address) }.map(Value::Text)
}

#[no_mangle]
pub unsafe extern "C" fn tparm(
    format: *const c_char, p1: c_long, p2: c_long, p3: c_long, p4: c_long,
    p5: c_long, p6: c_long, p7: c_long, p8: c_long, p9: c_long,
) -> *mut c_char {
    let Some(input) = (unsafe { capability_string(format) }) else {
        return ptr::null_mut();
    };
    let Some((count, strings)) = (unsafe { parameter_types(input) }) else {
        return ptr::null_mut();
    };
    let mut parameters = [Value::Number(0); 9];
    for (index, value) in [p1, p2, p3, p4, p5, p6, p7, p8, p9].into_iter().take(count).enumerate() {
        parameters[index] = if strings & (1 << index) != 0 {
            let Some(text) = (unsafe { text_parameter(ptr::with_exposed_provenance(value as usize)) }) else {
                return ptr::null_mut();
            };
            text
        } else {
            Value::Number(value as i32)
        };
    }
    unsafe { expand_parameters(input, parameters) }
}

#[no_mangle]
pub unsafe extern "C" fn tiparm(format: *const c_char, mut args: ...) -> *mut c_char {
    let Some(input) = (unsafe { capability_string(format) }) else {
        return ptr::null_mut();
    };
    let Some((count, strings)) = (unsafe { parameter_types(input) }) else {
        return ptr::null_mut();
    };
    let mut parameters = [Value::Number(0); 9];
    for (index, value) in parameters[..count].iter_mut().enumerate() {
        *value = if strings & (1 << index) != 0 {
            let Some(text) = (unsafe { text_parameter(args.next_arg::<*const c_char>()) }) else {
                return ptr::null_mut();
            };
            text
        } else {
            Value::Number(unsafe { args.next_arg::<c_int>() })
        };
    }
    unsafe { expand_parameters(input, parameters) }
}

unsafe fn expand_parameters(input: &[u8], params: [Value<'_>; 9]) -> *mut c_char {
    let variables = unsafe { cur_term.as_mut() }.map_or_else(
        || unsafe { &mut *ptr::addr_of_mut!(PARAMETER_VARIABLES) },
        |term| &mut term.parameters,
    );
    // The input may be the output of the previous call.
    let mut buffer = [0; PARAMETER_OUTPUT_SIZE];
    let Some(length) = parameter::expand_values(input, params, variables, &mut buffer[..PARAMETER_OUTPUT_SIZE - 1]) else {
        return ptr::null_mut();
    };
    let output = ptr::addr_of_mut!(PARAMETER_OUTPUT).cast::<u8>();
    unsafe { ptr::copy_nonoverlapping(buffer.as_ptr(), output, length + 1) };
    output.cast()
}

fn output_baud(fd: c_int) -> Option<u32> {
    let attrs = crate::tcgetattr(fd).ok()?;
    crate::termios::baud_rate(crate::termios::cfgetospeed(&attrs))
}

pub(crate) struct Delay {
    output_fd: c_int,
    flow_control: bool,
    padding_baud: Option<u32>,
    baud: Option<u32>,
}

impl Delay {
    pub(crate) fn new(terminal: Option<&Terminal>) -> Self {
        Self {
            output_fd: terminal.map_or(1, |term| term.output_fd),
            flow_control: terminal.is_some_and(|term| term.flag(b"xon", 20)),
            padding_baud: terminal.and_then(|term| term.number(b"pb", 5))
                .and_then(|baud| u32::try_from(baud).ok()),
            baud: None,
        }
    }

    pub(crate) fn required(&mut self, micros: u32, mandatory: bool) -> bool {
        micros != 0 && (mandatory || (!self.flow_control && self.padding_baud.is_none_or(|minimum| {
            let speed = self.baud.get_or_insert_with(|| output_baud(self.output_fd).unwrap_or(0));
            *speed >= minimum
        })))
    }

    pub(crate) fn sleep(micros: u64) -> Result<(), u32> {
        let mut request = crate::stat::Timespec::new((micros / 1_000_000) as i64, ((micros % 1_000_000) * 1000) as i32);
        loop {
            let mut remaining = crate::stat::Timespec::default();
            match crate::time::nanosleep(request, Some(&mut remaining)) {
                Err(EINTR) => request = remaining,
                result => return result,
            }
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn tputs(
    string: *const c_char, lines: c_int, output: Option<unsafe extern "C" fn(c_int) -> c_int>,
) -> c_int {
    let (Some(bytes), Some(output)) = (unsafe { capability_string(string) }, output) else {
        return -1;
    };
    let mut delay = Delay::new(unsafe { cur_term.as_ref() });
    unsafe { emit_bytes(bytes, lines.max(0) as u32, &mut delay, output) }
}

pub(crate) unsafe fn emit_bytes(
    bytes: &[u8], lines: u32, delay: &mut Delay, output: unsafe extern "C" fn(c_int) -> c_int,
) -> c_int {
    for part in padding::parts(bytes, lines) {
        match part {
            padding::Part::Bytes(bytes) => {
                for &byte in bytes {
                    unsafe { output(c_int::from(byte)) };
                }
            }
            padding::Part::Delay { micros, mandatory } => {
                if delay.required(micros, mandatory) && Delay::sleep(u64::from(micros)).is_err() {
                    return -1;
                }
            }
        }
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn putp(string: *const c_char) -> c_int {
    unsafe { tputs(string, 1, Some(crate::ffi::putchar)) }
}
