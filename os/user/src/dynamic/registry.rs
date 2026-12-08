//! Process symbol scopes and lifetime of mapped shared objects.

use super::{mapping::{File, Library}, program, Error};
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
    library: Option<Library>,
    path: [u8; PATH_MAX],
    device: u32,
    inode: u64,
    token: usize,
    opens: u32,
    global: bool,
    imports: u32,
    dependencies: Queue,
}

#[derive(Clone, Copy)]
struct Queue {
    slots: [u8; MODULES],
    len: usize,
    mask: u32,
}

impl Queue {
    const EMPTY: Self = Self { slots: [0; MODULES], len: 0, mask: 0 };

    fn push(&mut self, slot: usize) {
        if self.mask & (1 << slot) == 0 {
            self.slots[self.len] = slot as u8;
            self.len += 1;
            self.mask |= 1 << slot;
        }
    }

    fn extend(&mut self, other: Self) {
        for &slot in &other.slots[..other.len] {
            self.push(slot as usize);
        }
    }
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

    fn ordered(&self, mask: u32) -> impl Iterator<Item = (usize, &Module)> {
        let mut after = 0;
        core::iter::from_fn(move || {
            let item = self.modules.iter().enumerate()
                .filter(|(index, _)| mask & (1 << index) != 0)
                .filter_map(|(i, m)| m.as_ref().map(|m| (i, m)))
                .filter(|(_, module)| module.token > after)
                .min_by_key(|(_, module)| module.token)?;
            after = item.1.token;
            Some(item)
        })
    }

    fn global_mask(&self) -> u32 {
        self.modules.iter().enumerate().fold(0, |mask, (index, module)| {
            if module.as_ref().is_some_and(|module| module.global) { mask | (1 << index) } else { mask }
        })
    }

    fn resolve(&self, name: &[u8], mask: u32, before: usize) -> Result<Option<(usize, u32)>, Failure> {
        for (index, module) in self.ordered(mask).take_while(|(_, module)| module.token < before) {
            if let Some(library) = &module.library {
                if let Some(symbol) = library.symbol(name)? {
                    return Ok(Some((index, symbol as u32)));
                }
            }
        }
        Ok(None)
    }

    fn stage(&mut self, path: &[u8], created: &mut u32) -> Result<usize, Failure> {
        if path.is_empty() || path.len() >= PATH_MAX {
            return Err(Failure::InvalidName);
        }
        let (file, stat) = File::open(path)?;
        if let Some(index) = self.modules.iter().position(|m| m.as_ref()
            .is_some_and(|m| m.device == stat.st_dev && m.inode == stat.st_ino))
        {
            return Ok(index);
        }

        let slot = self.modules.iter().position(Option::is_none).ok_or(Failure::Full)?;
        let token = self.next;
        let next = token.checked_add(1).ok_or(Failure::Full)?;
        let library = Library::prepare(file, stat)?;
        let mut saved_path = [0; PATH_MAX];
        saved_path[..path.len()].copy_from_slice(path);
        self.modules[slot] = Some(Module {
            library: Some(library), path: saved_path, device: stat.st_dev, inode: stat.st_ino, token,
            opens: 0, global: false, imports: 0, dependencies: Queue::EMPTY,
        });
        *created |= 1 << slot;
        self.next = next;
        Ok(slot)
    }

    fn stage_dependency(&mut self, name: &[u8], created: &mut u32) -> Result<usize, Failure> {
        if name.contains(&b'/') {
            return self.stage(name, created);
        }
        let mut path = [0; PATH_MAX];
        for directory in [b"/lib/".as_slice(), b"/usr/lib/"] {
            let length = directory.len() + name.len();
            if length >= PATH_MAX { return Err(Failure::InvalidName); }
            path[..directory.len()].copy_from_slice(directory);
            path[directory.len()..length].copy_from_slice(name);
            match self.stage(&path[..length], created) {
                Err(Failure::Module(Error::System(error))) if error == crate::ENOENT => (),
                result => return result,
            }
        }
        Err(Failure::Module(Error::System(crate::ENOENT)))
    }

    fn stage_graph(&mut self, root: usize, created: &mut u32) -> Result<Queue, Failure> {
        let mut graph = Queue::EMPTY;
        graph.push(root);
        let mut cursor = 0;
        while cursor < graph.len {
            let slot = graph.slots[cursor] as usize;
            if *created & (1 << slot) != 0 {
                // Keep the module's inode in the table while reading its
                // dependencies so a cycle can resolve back to this slot.
                let library = self.modules[slot].as_mut().unwrap().library.take().unwrap();
                let mut dependencies = Queue::EMPTY;
                for dependency in library.needed()? {
                    dependencies.push(self.stage_dependency(dependency?, created)?);
                }
                let module = self.modules[slot].as_mut().unwrap();
                module.library = Some(library);
                module.dependencies = dependencies;
            }
            graph.extend(self.modules[slot].as_ref().unwrap().dependencies);
            cursor += 1;
        }
        Ok(graph)
    }

    fn link_graph(&mut self, graph: Queue, created: u32) -> Result<(), Failure> {
        let scope = self.global_mask() | graph.mask;
        for &slot in &graph.slots[..graph.len] {
            let slot = slot as usize;
            if created & (1 << slot) == 0 { continue; }
            let module = self.modules[slot].as_mut().unwrap();
            let token = module.token;
            let mut library = module.library.take().unwrap();
            let mut imports = 0;
            let mut failure = None;
            let path = module.path;
            let end = path.iter().position(|&b| b == 0).unwrap_or(path.len());
            let result = library.link(&path[..end], |name, defined| {
                if let Some(address) = program::symbol(name) {
                    return Some(address);
                }
                // Compiler-generated imports use the process's TLS runtime.
                if !defined && name == b"__emutls_get_address" {
                    return Some(pthread::emutls::__emutls_get_address as *const () as u32);
                }
                // The defining module is temporarily out of the search. An
                // earlier module may preempt it; otherwise its own value wins.
                let before = if defined { token } else { usize::MAX };
                match self.resolve(name, scope, before) {
                    Ok(Some((index, address))) => {
                        imports |= 1 << index;
                        Some(address)
                    }
                    Ok(None) => None,
                    Err(error) => {
                        failure = Some(error);
                        None
                    }
                }
            });
            if let Some(error) = failure { return Err(error); }
            result?;
            let module = self.modules[slot].as_mut().unwrap();
            module.library = Some(library);
            module.imports = imports;
        }
        Ok(())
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
        let mut created = 0;
        let saved_next = self.next;
        let result = (|| {
            let root = self.stage(path, &mut created)?;
            let graph = self.stage_graph(root, &mut created)?;
            self.link_graph(graph, created)?;
            let module = self.modules[root].as_mut().unwrap();
            module.opens = module.opens.checked_add(1).ok_or(Failure::Full)?;
            let token = module.token;
            if mode & GLOBAL != 0 {
                for &slot in &graph.slots[..graph.len] {
                    self.modules[slot as usize].as_mut().unwrap().global = true;
                }
            }
            Ok(token)
        })();
        if result.is_err() {
            for (slot, module) in self.modules.iter_mut().enumerate() {
                if created & (1 << slot) != 0 { *module = None; }
            }
            self.next = saved_next;
        }
        result
    }

    pub(crate) fn symbol(&self, handle: usize, name: &[u8]) -> Result<u32, Failure> {
        if name.is_empty() { return Err(Failure::InvalidName); }
        if handle == PROCESS && self.process_opens != 0 {
            if let Some(address) = program::symbol(name) {
                return Ok(address);
            }
            return self.resolve(name, self.global_mask(), usize::MAX)?
                .map(|(_, address)| address).ok_or(Failure::NotFound);
        }
        let root = self.modules.iter().position(|m| m.as_ref().is_some_and(|m| m.token == handle && m.opens != 0))
            .ok_or(Failure::InvalidHandle)?;
        let mut queue = Queue::EMPTY;
        queue.push(root);
        let mut cursor = 0;
        while cursor < queue.len {
            let index = queue.slots[cursor] as usize;
            let module = self.modules[index].as_ref().ok_or(Failure::InvalidHandle)?;
            let library = module.library.as_ref().ok_or(Failure::InvalidHandle)?;
            if let Some(address) = library.symbol(name)? {
                return Ok(address as u32);
            }
            queue.extend(module.dependencies);
            for (provider, _) in self.ordered(module.imports) {
                queue.push(provider);
            }
            cursor += 1;
        }
        Err(Failure::NotFound)
    }

    pub(crate) fn address(&self, address: u32) -> Result<Description, Failure> {
        for module in self.modules.iter().flatten() {
            let library = module.library.as_ref().ok_or(Failure::InvalidHandle)?;
            if let Some(description) = library.describe(address)? {
                let (name, value) = description.symbol.map_or((core::ptr::null(), 0), |(name, value)| (name.as_ptr(), value));
                return Ok(Description { path: module.path.as_ptr(), base: description.base, name, address: value });
            }
        }
        Err(Failure::NotFound)
    }

    pub(crate) fn retain(&mut self, handle: usize) -> Result<(), Failure> {
        let module = self.modules.iter_mut().flatten().find(|module| module.token == handle && module.opens != 0)
            .ok_or(Failure::InvalidHandle)?;
        module.opens = module.opens.checked_add(1).ok_or(Failure::Full)?;
        Ok(())
    }

    pub(crate) fn close(&mut self, handle: usize) -> Result<(), Failure> {
        if handle == PROCESS && self.process_opens != 0 {
            self.process_opens -= 1;
            return Ok(());
        }
        let module = self.modules.iter_mut().flatten().find(|m| m.token == handle && m.opens != 0)
            .ok_or(Failure::InvalidHandle)?;
        module.opens -= 1;
        let mut live = Queue::EMPTY;
        for (slot, module) in self.modules.iter().enumerate() {
            if module.as_ref().is_some_and(|module| module.opens != 0) { live.push(slot); }
        }
        let mut cursor = 0;
        while cursor < live.len {
            let slot = live.slots[cursor] as usize;
            let module = self.modules[slot].as_ref().unwrap();
            live.extend(module.dependencies);
            for (provider, _) in self.ordered(module.imports) { live.push(provider); }
            cursor += 1;
        }
        for (slot, module) in self.modules.iter_mut().enumerate() {
            if live.mask & (1 << slot) == 0 { *module = None; }
        }
        Ok(())
    }
}
