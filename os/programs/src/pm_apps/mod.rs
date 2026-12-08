//! Native desktop utilities. PMWIN owns the session and PMGPI owns drawing.
//! Process, filesystem and printer operations use the existing POSIX namespace.

extern crate alloc;

mod command;
mod files;
mod view;

use alloc::{format, vec::Vec};
use core::{ffi::{c_void, CStr}, ptr};

use dcpu32_gpi::metafile::Metafile;
use dcpu32_user::{
    chdir, close, current_umask, dirent::{DT_DIR, DT_REG}, fchdir, fstat, getcwd, geteuid, lstat, mkdir, open, rename,
    rmdir, spawn::{posix_spawn, posix_spawnp}, stat, stat::{S_IFDIR, S_IFMT}, unlink, waitpid,
    AT_FDCWD, EACCES, EEXIST, EINVAL, EIO, ENOENT, O_CLOEXEC, O_DIRECTORY, O_NOFOLLOW, O_RDONLY, PATH_MAX, WNOHANG,
};
use dcpu32_win_user::pmwin::{
    Message, Thread, WindowPos, HWND_DESKTOP, SWP_ACTIVATE, SWP_RESTORE, SWP_SHOW, WM_CLOSE,
    WM_TIMER,
};

use crate::{
    file_copy::{Copier, Links, Options, Pair}, gpi_printer::publish_standard_spool, io::diagnostic,
    pmwin_abi::QUEUE_API as PM, startup::Startup,
};
use view::{View, CLOSE, PRIMARY, RESIZE, SELECTION};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum App { Starter, Files, Settings, Desktop, PrintQueue }

const UTILITIES: &[(&[u8], &[u8])] = &[
    (b"/bin/pmexec", b"Program Starter"),
    (b"/bin/pmfile", b"File Manager"),
    (b"/bin/pmcpl", b"Control Panel"),
    (b"/bin/pmshell", b"Desktop Tasks"),
    (b"/bin/pmspool", b"Print Queue"),
];
const SETTINGS: &[(i16, &[u8], i32, i32)] = &[
    (0, b"Swap primary mouse button (0/1)", 0, 1),
    (1, b"Double-click interval (ms)", 1, 10_000),
    (9, b"Cursor blink interval (ms, 0 to disable)", 0, 10_000),
];

impl App {
    fn controls(self) -> (&'static CStr, &'static CStr, &'static [&'static CStr], bool) {
        match self {
            Self::Starter => (c"Program Starter", c"Program and arguments",
                &[c"Launch", c"Close"], true),
            Self::Files => (c"File Manager", c"Directory",
                &[c"Open", c"Up", c"Go to", c"New folder", c"Copy to", c"Move to", c"Delete", c"Refresh", c"Close"], true),
            Self::Settings => (c"Control Panel", c"Session input settings",
                &[c"Apply", c"Test bell", c"Refresh", c"Close"], true),
            Self::Desktop => (c"Desktop Tasks", c"Application windows",
                &[c"Switch", c"End task", c"Refresh", c"Starter", c"Close"], false),
            Self::PrintQueue => (c"Print Queue", c"IBM_Q_STD file to submit",
                &[c"Print", c"Submit file", c"Cancel job", c"Retry job", c"Refresh", c"Close"], true),
        }
    }
}

struct Row {
    label: Vec<u8>,
    name: Vec<u8>,
    window: u32,
}

impl Row {
    fn with_name(label: Vec<u8>, name: &[u8]) -> Self {
        Self { label, name: name.to_vec(), window: 0 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChildWork { Launch, Move, Print }

struct State<'a> {
    app: App,
    rows: Vec<Row>,
    env: Vec<&'a [u8]>,
    search: Option<&'a [u8]>,
    children: Vec<(i32, ChildWork)>,
    pending: Option<(u32, Vec<u8>, Vec<u8>)>,
}

pub fn run(app: App, startup: &Startup<'_>) -> i32 {
    use dcpu32_user::ffi::{pthread_attr_setstacksize, pthread_create, PthreadAttr};

    #[cfg(feature = "fontations")]
    unsafe {
        let _ = dcpu32_user::ffi::setlocale(dcpu32_user::ffi::LC_CTYPE, c"".as_ptr());
    }

    // A native paint callback can need nearly the entire 64 KiB process
    // stack while constructing a presentation space. The window thread
    // keeps the standard POSIX guard page and room for its callers.
    let mut attributes = PthreadAttr::default();
    let mut context = (app, startup);
    let mut worker = 0;
    let status = unsafe { pthread_attr_setstacksize(&mut attributes, 128 * 1024) };
    if status != 0 { return report_failure(status as u32); }
    // The main thread keeps the startup context alive until the window
    // thread has finished and never accesses it while the callback runs.
    let status = unsafe {
        pthread_create(&mut worker, &attributes, window_thread, ptr::from_mut(&mut context).cast())
    };
    if status != 0 { return report_failure(status as u32); }
    loop {
        match dcpu32_user::pthread::thread_join(worker) {
            Ok(0) => return 0,
            Ok(error) => return report_failure(error),
            Err(dcpu32_user::EINTR) => (),
            Err(error) => dcpu32_user::exit(report_failure(error)),
        }
    }
}


unsafe extern "C" fn window_thread(context: *mut c_void) -> *mut c_void {
    let &(app, startup) = unsafe { &*context.cast::<(App, &Startup<'_>)>() };
    ptr::without_provenance_mut(run_window(app, startup).err().unwrap_or_default() as usize)
}

fn report_failure(error: u32) -> i32 {
    diagnostic(b"desktop utility", b"", status_error(error).as_bytes());
    1
}

fn run_window(app: App, startup: &Startup<'_>) -> Result<(), u32> {
    let mut operands = startup.operands();
    let first = operands.next();
    if app == App::Files {
        if let Some(path) = first { chdir(path)?; }
    }
    if app == App::PrintQueue {
        let uid = geteuid()?;
        let path = format!("/tmp/pm-print-{uid}");
        let path = first.unwrap_or(path.as_bytes());
        if let Err(error) = mkdir(path, 0o700) {
            if error != EEXIST { return Err(error); }
        }
        let fd = open(path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)?;
        let result = fstat(fd).and_then(|info| {
            if info.st_mode & S_IFMT != S_IFDIR || info.st_uid != uid || info.st_mode & 0o077 != 0 {
                return Err(EACCES);
            }
            fchdir(fd)
        });
        let closed = close(fd);
        result.and(closed)?;
    }
    let mut state = State {
        app, rows: Vec::new(), env: startup.environment().collect(), children: Vec::new(), pending: None,
        search: startup.environment_value(c"PATH").map(CStr::to_bytes),
    };
    (PM.initialize_system)();
    let mut storage = [Message::default(); 32];
    let mut thread = Thread::new(&mut storage);
    let anchor = (PM.initialize)(&mut thread, 0);
    let queue = (PM.create)(&mut thread, anchor, 32);
    if queue == 0 { return pm_failure(&thread, anchor, b"cannot create message queue"); }
    let (title, caption, buttons, has_entry) = app.controls();
    let result = (|| {
        let view = View::new(&mut thread, anchor, title, caption, buttons, has_entry)?;
        let result = (|| {
            state.refresh(&view, &mut thread, None)?;
            if !view.show(&mut thread, anchor, 624, 302) {
                return pm_failure(&thread, anchor, b"cannot show main window");
            }
            if app == App::Starter {
                if let Some(program) = first {
                    let argv: Vec<_> = core::iter::once(program).chain(operands).collect();
                    match state.spawn(&argv, ChildWork::Launch) {
                        Ok(()) => view.status(&mut thread, b"Program started"),
                        Err(error) => view.status(&mut thread, status_error(error).as_bytes()),
                    }
                }
            }
            if (PM.start_timer)(&thread, anchor, view.client, 1, 500) == 0 {
                return pm_failure(&thread, anchor, b"cannot start the session timer");
            }
            let mut message = Message::default();
            while (PM.get)(&mut thread, anchor, Some(&mut message), 0, 0, 0) != 0 {
                if message.id == WM_TIMER {
                    state.reap(&view, &mut thread);
                    continue;
                }
                let entry_action = match app {
                    App::Files => PRIMARY + 2,
                    App::PrintQueue => PRIMARY + 1,
                    _ => PRIMARY,
                };
                if !view.keyboard(&mut thread, &message, entry_action) {
                    (PM.dispatch_message)(&mut thread, anchor, Some(&message));
                }
                let action = view::take_action();
                if action == CLOSE || action == PRIMARY + buttons.len() as u32 - 1 { break; }
                if action == RESIZE { view.layout(&mut thread, anchor, true); }
                if action == SELECTION || action >= PRIMARY {
                    if let Err(error) = state.activate(action, &view, &mut thread) {
                        view.status(&mut thread, status_error(error).as_bytes());
                    }
                }
                state.reap(&view, &mut thread);
            }
            Ok(())
        })();
        (PM.stop_timer)(&thread, anchor, view.client, 1);
        (PM.destroy_window)(&mut thread, view.frame);
        result
    })();
    (PM.destroy)(&mut thread, queue);
    (PM.terminate)(&mut thread, anchor);
    result
}

impl State<'_> {
    fn spawn(&mut self, argv: &[&[u8]], work: ChildWork) -> Result<(), u32> {
        let path = *argv.first().filter(|path| !path.is_empty()).ok_or(EINVAL)?;
        let pid = posix_spawnp(path, self.search, None, None, argv, &self.env)?;
        self.children.push((pid, work));
        Ok(())
    }

    fn reap(&mut self, view: &View, thread: &mut Thread<'_>) {
        let mut completed = None;
        self.children.retain(|&(pid, work)| {
            let success = match waitpid(pid, WNOHANG) {
                Ok((0, _)) | Err(dcpu32_user::EINTR) => return true,
                Ok((_, status)) => status == 0,
                Err(_) => false,
            };
            if work != ChildWork::Launch { completed = Some((work, success)); }
            false
        });
        if let Some((work, success)) = completed {
            let _ = self.refresh(view, thread, None);
            let status: &[u8] = match (work, success) {
                (ChildWork::Print, true) => b"Queue processed",
                (ChildWork::Print, false) => b"Print failed. Check retained jobs.",
                (ChildWork::Move, true) => b"Moved",
                (ChildWork::Move, false) => b"Move failed. Check source and destination.",
                (ChildWork::Launch, _) => return,
            };
            view.status(thread, status);
        }
    }

    fn refresh(&mut self, view: &View, thread: &mut Thread<'_>, select: Option<&[u8]>) -> Result<(), u32> {
        let rows = match self.app {
            App::Starter => UTILITIES.iter().map(|&(name, label)| Row::with_name(label.to_vec(), name)).collect(),
            App::Files => {
                let mut cwd = [0; PATH_MAX];
                view.caption(thread, getcwd(&mut cwd)?);
                files::entries()?.iter().map(|entry| {
                    let name = entry.name();
                    let mut label = name.to_vec();
                    if entry.d_type == DT_DIR { label.push(b'/'); }
                    Row::with_name(label, name)
                }).collect()
            }
            App::Settings => SETTINGS.iter().map(|&(id, name, _, _)| {
                let mut label = name.to_vec();
                label.extend_from_slice(format!(" = {}", (PM.query_sys_value)(HWND_DESKTOP, id)).as_bytes());
                Row::with_name(label, name)
            }).collect(),
            App::Desktop => desktop_rows(view, thread),
            App::PrintQueue => files::entries()?.iter().filter_map(|entry| {
                let name = entry.name();
                let state = job_state(name)?;
                if entry.d_type != DT_REG { return None; }
                let mut label = state.to_vec();
                label.extend_from_slice(name);
                Some(Row::with_name(label, name))
            }).collect(),
        };
        self.rows = rows;
        let count = view.rows(thread, self.rows.iter().map(|row| &row.label));
        self.rows.truncate(count);
        if let Some(index) = select.and_then(|name| self.rows.iter().position(|row| row.name == name)) {
            view.select(thread, index);
        } else if self.app == App::Settings {
            view.select(thread, 0);
            self.setting_input(view, thread, 0);
        }
        Ok(())
    }

    fn activate(&mut self, action: u32, view: &View, thread: &mut Thread<'_>) -> Result<(), u32> {
        let index = view.selected(thread);
        if action == SELECTION {
            self.pending = None;
            if let Some(index) = index {
                if self.app == App::Settings { self.setting_input(view, thread, index); }
                if self.app == App::Starter {
                    if let Some(row) = self.rows.get(index) { view.set_input(thread, &row.name); }
                }
            }
            return Ok(());
        }
        let result = match self.app {
            App::Starter if action == PRIMARY => {
                let input = view.input(thread);
                let mut words = command::words(&input).ok_or(EINVAL)?;
                if words.is_empty() {
                    let row = index.and_then(|index| self.rows.get(index)).ok_or(EINVAL)?;
                    words.push(row.name.clone());
                }
                let args: Vec<_> = words.iter().map(Vec::as_slice).collect();
                self.spawn(&args, ChildWork::Launch)?;
                b"Program started".as_slice()
            }
            App::Starter => return Ok(()),
            App::Files => return self.file_action(action, index, view, thread),
            App::Settings => return self.setting_action(action, index, view, thread),
            App::Desktop => return self.desktop_action(action, index, view, thread),
            App::PrintQueue => return self.print_action(action, index, view, thread),
        };
        view.status(thread, result);
        Ok(())
    }

    fn selected_name(&self, index: Option<usize>) -> Result<Vec<u8>, u32> {
        index.and_then(|index| self.rows.get(index)).map(|row| row.name.clone()).ok_or(EINVAL)
    }

    fn confirm(&mut self, action: u32, name: &[u8], target: &[u8], view: &View, thread: &mut Thread<'_>) -> bool {
        let matches = self.pending.take().is_some_and(|(previous, old_name, old_target)|
            previous == action && old_name == name && old_target == target);
        if !matches {
            self.pending = Some((action, name.to_vec(), target.to_vec()));
            view.status(thread, b"Press the same button again to confirm");
        }
        matches
    }

    fn file_action(&mut self, action: u32, index: Option<usize>, view: &View, thread: &mut Thread<'_>) -> Result<(), u32> {
        let input = view.input(thread);
        if !matches!(action, 14..=16) { self.pending = None; }
        let status: &[u8] = match action {
            10 => {
                let name = self.selected_name(index)?;
                if stat(&name)?.st_mode & S_IFMT == S_IFDIR {
                    chdir(&name)?;
                } else {
                    let mut path = b"./".to_vec();
                    path.extend_from_slice(&name);
                    self.spawn(&[&path], ChildWork::Launch)?;
                    view.status(thread, b"Program started");
                    return Ok(());
                }
                b"Directory opened"
            }
            11 => { chdir(b"..")?; b"Parent directory opened" }
            12 => { chdir(&input)?; b"Directory opened" }
            13 => { mkdir(&input, 0o777)?; b"Folder created" }
            14 | 15 => {
                let name = self.selected_name(index)?;
                if input.is_empty() { return Err(EINVAL); }
                if !self.confirm(action, &name, &input, view, thread) { return Ok(()); }
                if action == 15 {
                    match rename(&name, &input) {
                        Ok(()) => b"Moved",
                        Err(dcpu32_user::EXDEV) => {
                            if self.children.iter().any(|&(_, work)| work == ChildWork::Move) {
                                return Err(dcpu32_user::EBUSY);
                            }
                            self.spawn(&[b"/bin/mv", b"-f", b"--", &name, &input], ChildWork::Move)?;
                            view.status(thread, b"Moving between filesystems");
                            return Ok(());
                        }
                        Err(error) => return Err(error),
                    }
                } else {
                    let mut copier = Copier::new(Options {
                        force: false, preserve: false, recursive: true, links: Links::Physical,
                    }, current_umask()?, None);
                    copier.entry(Pair::new(AT_FDCWD, &name, AT_FDCWD, &input));
                    if copier.failed { return Err(EIO); }
                    b"Copied"
                }
            }
            16 => {
                let name = self.selected_name(index)?;
                if !self.confirm(action, &name, b"", view, thread) { return Ok(()); }
                if lstat(&name)?.st_mode & S_IFMT == S_IFDIR { rmdir(&name)?; } else { unlink(&name)?; }
                b"Deleted"
            }
            17 => b"Directory refreshed",
            _ => return Ok(()),
        };
        self.refresh(view, thread, None)?;
        view.set_input(thread, b"");
        view.status(thread, status);
        Ok(())
    }

    fn setting_input(&self, view: &View, thread: &mut Thread<'_>, index: usize) {
        if let Some(&(id, _, _, _)) = SETTINGS.get(index) {
            view.set_input(thread, format!("{}", (PM.query_sys_value)(HWND_DESKTOP, id)).as_bytes());
        }
    }

    fn setting_action(&mut self, action: u32, index: Option<usize>, view: &View, thread: &mut Thread<'_>) -> Result<(), u32> {
        let index = index.unwrap_or(0);
        let status: &[u8] = match action {
            10 => {
                let &(id, name, min, max) = SETTINGS.get(index).ok_or(EINVAL)?;
                let input = view.input(thread);
                let value = core::str::from_utf8(&input).ok().and_then(|value| value.trim().parse::<i32>().ok())
                    .filter(|value| (min..=max).contains(value)).ok_or(EINVAL)?;
                if (PM.set_sys_value)(HWND_DESKTOP, id, value) == 0 { return Err(EIO); }
                self.refresh(view, thread, Some(name))?;
                self.setting_input(view, thread, index);
                b"Setting applied"
            }
            11 => {
                if (PM.alarm)(HWND_DESKTOP, 1) == 0 { return Err(EIO); }
                b"Bell requested"
            }
            12 => { self.refresh(view, thread, None)?; b"Settings refreshed" }
            _ => return Ok(()),
        };
        view.status(thread, status);
        Ok(())
    }

    fn desktop_action(&mut self, action: u32, index: Option<usize>, view: &View, thread: &mut Thread<'_>) -> Result<(), u32> {
        let status: &[u8] = match action {
            10 | 11 => {
                let window = index.and_then(|index| self.rows.get(index)).ok_or(EINVAL)?.window;
                if action == 10 {
                    if (PM.set_window_pos)(thread, &WindowPos { window, flags: SWP_SHOW | SWP_RESTORE | SWP_ACTIVATE,
                        ..WindowPos::default() }) == 0 { return Err(ENOENT); }
                    b"Activated"
                } else {
                    if (PM.post_window)(thread, window, WM_CLOSE as u16, 0, 0) == 0 { return Err(ENOENT); }
                    b"Close requested"
                }
            }
            12 => { self.refresh(view, thread, None)?; b"Task list refreshed" }
            13 => { self.spawn(&[b"/bin/pmexec"], ChildWork::Launch)?; b"Starter opened" }
            _ => return Ok(()),
        };
        view.status(thread, status);
        Ok(())
    }

    fn print_action(&mut self, action: u32, index: Option<usize>, view: &View, thread: &mut Thread<'_>) -> Result<(), u32> {
        if action != 12 { self.pending = None; }
        let status: &[u8] = match action {
            10 => {
                if self.children.iter().any(|&(_, work)| work == ChildWork::Print) { return Err(dcpu32_user::EBUSY); }
                let path = b"/bin/gpi-spooler";
                let pid = posix_spawn(path, None, None, &[path, b"--desktop-once", b"."], &self.env)?;
                self.children.push((pid, ChildWork::Print));
                b"Printing queued jobs"
            }
            11 => {
                let path = view.input(thread);
                let mut bytes = files::regular_file(&path, 8 * 1024 * 1024)?;
                let spool = Metafile::load(&mut bytes).map_err(|_| EINVAL)?;
                let mut scratch = Vec::new();
                scratch.try_reserve_exact(spool.bytes().len()).map_err(|_| dcpu32_user::ENOMEM)?;
                scratch.resize(spool.bytes().len(), 0);
                spool.spool_clip_slots(&mut scratch).map_err(|_| EINVAL)?;
                queue_job(|name| publish_standard_spool(name, spool.bytes()))?;
                view.set_input(thread, b"");
                b"Job queued"
            }
            12 => {
                let name = self.selected_name(index)?;
                if !matches!(job_state(&name), Some(b"Queued   " | b"Failed   ")) { return Err(EACCES); }
                if !self.confirm(action, &name, b"", view, thread) { return Ok(()); }
                unlink(&name)?;
                b"Job canceled"
            }
            13 => {
                let name = self.selected_name(index)?;
                if !name.starts_with(b".failed-") { return Err(EINVAL); }
                queue_job(|new_name| match lstat(new_name) {
                    Err(ENOENT) => rename(&name, new_name),
                    Ok(_) => Err(EEXIST),
                    Err(error) => Err(error),
                })?;
                b"Job requeued"
            }
            14 => b"Queue refreshed",
            _ => return Ok(()),
        };
        self.refresh(view, thread, None)?;
        view.status(thread, status);
        Ok(())
    }
}

fn desktop_rows(view: &View, thread: &mut Thread<'_>) -> Vec<Row> {
    let mut rows = Vec::new();
    let enumeration = (PM.begin_enum_windows)(thread, HWND_DESKTOP);
    if enumeration == 0 { return rows; }
    loop {
        let window = (PM.get_next_window)(thread, enumeration);
        if window == 0 { break; }
        if window == view.frame { continue; }
        let mut pid = 0;
        if (PM.query_window_process)(thread, window, Some(&mut pid), None) == 0 { continue; }
        let mut title = view::text(thread, window);
        if title.is_empty() { continue; }
        title.extend_from_slice(format!("  [PID {pid}]").as_bytes());
        rows.push(Row { label: title, name: Vec::new(), window });
    }
    (PM.end_enum_windows)(thread, enumeration);
    rows
}

fn job_state(name: &[u8]) -> Option<&'static [u8]> {
    if name.starts_with(b".failed-") { Some(b"Failed   ") }
    else if name.starts_with(b".printing-") { Some(b"Printing ") }
    else if name.ends_with(b".met") && !name.starts_with(b".") { Some(b"Queued   ") }
    else { None }
}

fn queue_job(mut publish: impl FnMut(&[u8]) -> Result<(), u32>) -> Result<(), u32> {
    let sequence = dcpu32_user::time::monotonic_micros()?;
    let pid = dcpu32_user::getpid()?;
    for attempt in 0..32 {
        let name = format!("{sequence:016x}-{pid:08x}-{attempt:02x}.met");
        match publish(name.as_bytes()) {
            Err(EEXIST) => (),
            result => return result,
        }
    }
    Err(EEXIST)
}

fn pm_failure<T>(thread: &Thread<'_>, anchor: u32, operation: &[u8]) -> Result<T, u32> {
    let code = format!("PMWIN error {:#010x}", (PM.get_last_error)(thread, anchor));
    diagnostic(b"desktop utility", operation, code.as_bytes());
    Err(EIO)
}

fn status_error(error: u32) -> alloc::string::String {
    match error {
        EINVAL => "Select an item or enter a valid value".into(),
        EACCES => "Permission denied".into(),
        ENOENT => "Item no longer exists or path was not found".into(),
        EEXIST => "Name already exists".into(),
        dcpu32_user::EBUSY => "Already busy".into(),
        _ => format!("Operation failed (POSIX error {error})"),
    }
}
