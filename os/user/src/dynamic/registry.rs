//! Process symbol scopes and lifetime of mapped shared objects.

use super::{mapping::{File, Library}, Error};
use crate::{pthread::{self, Mutex}, PATH_MAX};
use dcpu32_os_abi::{task_slot, MAX_TASKS};

pub(crate) const LAZY: i32 = 1;
pub(crate) const NOW: i32 = 2;
pub(crate) const GLOBAL: i32 = 4;
pub(crate) const LOCAL: i32 = 8;
const PROCESS: usize = usize::MAX;
const MODULES: usize = 32;

#[derive(Clone, Copy)]
pub(crate) enum Failure {
    InvalidMode,
    InvalidHandle,
    InvalidName,
    NotFound,
    Full,
    Module(Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self { Self::Module(error) }
}

#[derive(Clone, Copy)]
struct Report {
    thread: u32,
    error: Option<Failure>,
}

struct Module {
    library: Library,
    path: [u8; PATH_MAX],
    device: u32,
    inode: u64,
    token: usize,
    opens: u32,
    global: bool,
    imports: u32,
}

pub(crate) struct Description {
    pub path: *const u8,
    pub base: u32,
    pub name: *const u8,
    pub address: u32,
}

pub(crate) struct Registry {
    modules: [Option<Module>; MODULES],
    errors: [Report; MAX_TASKS],
    next: usize,
    process_opens: u32,
}

static LOCK: Mutex = Mutex::new();
static mut STATE: Registry = Registry {
    modules: [const { None }; MODULES],
    errors: [Report { thread: 0, error: None }; MAX_TASKS],
    next: 1,
    process_opens: 0,
};

pub(crate) fn reset_in_child() { LOCK.reset_in_child(); }

pub(crate) fn with_registry<T>(operate: impl FnOnce(&mut Registry) -> Result<T, Failure>) -> Result<T, Failure> {
    LOCK.lock().map_err(|error| Failure::Module(Error::System(error)))?;
    // The state lock serializes handle publication, symbol resolution and unmapping.
    let registry = unsafe { &mut *(&raw mut STATE) };
    let result = operate(registry);
    if let Err(error) = result.as_ref() {
        let thread = pthread::thread_self();
        if let Some(slot) = task_slot(thread) {
            registry.errors[slot] = Report { thread, error: Some(*error) };
        }
    }
    let _ = LOCK.unlock();
    result
}

impl Registry {
    pub(crate) fn take_error(&mut self) -> Option<Failure> {
        let thread = pthread::thread_self();
        let slot = task_slot(thread)?;
        let report = &mut self.errors[slot];
        if report.thread == thread { report.error.take() } else { None }
    }

    fn globals(&self, name: &[u8]) -> Result<Option<(usize, u32)>, Failure> {
        let mut after = 0;
        while let Some((index, module)) = self.modules.iter().enumerate()
            .filter_map(|(i, m)| m.as_ref().map(|m| (i, m)))
            .filter(|(_, module)| module.global && module.token > after)
            .min_by_key(|(_, module)| module.token)
        {
            if let Some(symbol) = module.library.symbol(name)? {
                return Ok(Some((index, symbol as u32)));
            }
            after = module.token;
        }
        Ok(None)
    }

    pub(crate) fn open(&mut self, path: Option<&[u8]>, mode: i32) -> Result<usize, Failure> {
        if !matches!(mode & (LAZY | NOW), LAZY | NOW) || mode & (GLOBAL | LOCAL) == (GLOBAL | LOCAL)
            || mode & !(LAZY | NOW | GLOBAL | LOCAL) != 0
        {
            return Err(Failure::InvalidMode);
        }
        let Some(path) = path else {
            self.process_opens = self.process_opens.checked_add(1).ok_or(Failure::Full)?;
            return Ok(PROCESS);
        };
        if path.is_empty() || path.len() >= PATH_MAX {
            return Err(Failure::InvalidName);
        }
        let (file, stat) = File::open(path)?;
        if let Some(module) = self.modules.iter_mut().flatten()
            .find(|m| m.device == stat.st_dev && m.inode == stat.st_ino)
        {
            module.opens = module.opens.checked_add(1).ok_or(Failure::Full)?;
            module.global |= mode & GLOBAL != 0;
            return Ok(module.token);
        }

        let slot = self.modules.iter().position(Option::is_none).ok_or(Failure::Full)?;
        let token = self.next;
        let next = token.checked_add(1).ok_or(Failure::Full)?;
        let mut imports = 0;
        let mut failure = None;
        let loaded = Library::from_file(file, stat, |name| match self.globals(name) {
            Ok(Some((index, address))) => {
                imports |= 1 << index;
                Some(address)
            }
            Ok(None) => None,
            Err(error) => {
                failure = Some(error);
                None
            }
        });
        if let Some(error) = failure { return Err(error); }
        let library = loaded?;
        let mut saved_path = [0; PATH_MAX];
        saved_path[..path.len()].copy_from_slice(path);
        self.modules[slot] = Some(Module {
            library, path: saved_path, device: stat.st_dev, inode: stat.st_ino, token,
            opens: 1, global: mode & GLOBAL != 0, imports,
        });
        self.next = next;
        Ok(token)
    }

    pub(crate) fn symbol(&self, handle: usize, name: &[u8]) -> Result<u32, Failure> {
        if name.is_empty() { return Err(Failure::InvalidName); }
        if handle == PROCESS && self.process_opens != 0 {
            return self.globals(name)?.map(|(_, address)| address).ok_or(Failure::NotFound);
        }
        let root = self.modules.iter().position(|m| m.as_ref().is_some_and(|m| m.token == handle && m.opens != 0))
            .ok_or(Failure::InvalidHandle)?;
        let mut current = 1 << root;
        let mut visited = current;
        while current != 0 {
            let mut next = 0;
            while current != 0 {
                let (index, module) = self.modules.iter().enumerate()
                    .filter(|(index, _)| current & (1 << index) != 0)
                    .filter_map(|(index, module)| module.as_ref().map(|module| (index, module)))
                    .min_by_key(|(_, module)| module.token)
                    .ok_or(Failure::InvalidHandle)?;
                current &= !(1 << index);
                if let Some(address) = module.library.symbol(name)? {
                    return Ok(address as u32);
                }
                next |= module.imports;
            }
            current = next & !visited;
            visited |= current;
        }
        Err(Failure::NotFound)
    }

    pub(crate) fn address(&self, address: u32) -> Result<Description, Failure> {
        for module in self.modules.iter().flatten() {
            if let Some(description) = module.library.describe(address)? {
                let (name, value) = description.symbol.map_or((core::ptr::null(), 0), |(name, value)| (name.as_ptr(), value));
                return Ok(Description { path: module.path.as_ptr(), base: description.base, name, address: value });
            }
        }
        Err(Failure::NotFound)
    }

    pub(crate) fn close(&mut self, handle: usize) -> Result<(), Failure> {
        if handle == PROCESS && self.process_opens != 0 {
            self.process_opens -= 1;
            return Ok(());
        }
        let module = self.modules.iter_mut().flatten().find(|m| m.token == handle && m.opens != 0)
            .ok_or(Failure::InvalidHandle)?;
        module.opens -= 1;
        loop {
            let imported = self.modules.iter().flatten().fold(0, |mask, module| mask | module.imports);
            let dead = self.modules.iter().enumerate().position(|(slot, module)| {
                module.as_ref().is_some_and(|module| module.opens == 0 && imported & (1 << slot) == 0)
            });
            let Some(slot) = dead else { break };
            self.modules[slot] = None;
        }
        Ok(())
    }
}
