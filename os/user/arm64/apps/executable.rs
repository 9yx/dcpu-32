//! Signed AArch64 ELF contract. One RX and one RW segment per image.
#[path = "../../src/dynamic/elf64.rs"]
mod elf64;
pub const SPLIT: usize = 0x180000;
const BASE: usize = 0x42000000;
#[path = "../../../arch/arm64/exec_layout.rs"]
pub mod layout;
pub use layout::LIMIT;
pub const BLOCK: usize = 2048;
pub const ENTRY: usize = 0x42001000;
pub const TRAILER: usize = 56;
pub struct Image<'a> {
    pub text: &'a [u8],
    pub dynamic: Option<elf64::Dynamic<'a>>,
    pub size: usize,
    pub memory: usize,
    pub name: &'a [u8],
    pub generation: u64,
    pub data: &'a [u8],
    pub text_len: usize,
}
pub fn valid_name(name: &[u8]) -> bool {
    name.len() <= 16
        && name.first().is_some_and(u8::is_ascii_lowercase)
        && name.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}
pub fn library_name(name: &[u8]) -> bool {
    name.len() <= 16
        && name
            .strip_prefix(b"lib")
            .and_then(|s| s.strip_suffix(b".so"))
            .is_some_and(|stem| !stem.is_empty() && stem.iter().all(u8::is_ascii_lowercase))
}
pub fn parse(bytes: &[u8]) -> Option<Image<'_>> {
    if !(4097..=LIMIT).contains(&bytes.len()) || bytes.len() % BLOCK != 0 {
        return None;
    }
    let end = bytes.len() - TRAILER;
    let u64_at = |i: usize| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
    let library = u64_at(16) == 0x0000000100b70003;
    let base = if library { 0 } else { BASE };
    let dynamic = matches!(bytes[56], 3 | 4);
    let capacity = match (library, dynamic) {
        (true, false) => return None,
        (true, true) => LIMIT - SPLIT,
        (false, true) => SPLIT,
        (false, false) => LIMIT,
    };
    if bytes.len() > capacity
        || &bytes[..7] != b"\x7fELF\x02\x01\x01"
        || (!library && u64_at(16) != 0x0000000100b70002)
        || u64_at(24) != if library { 0 } else { ENTRY as u64 }
        || u64_at(32) != 64
        || bytes[52..58] != [64, 0, 56, 0, if dynamic { bytes[56] } else { 2 }, 0]
        || u64_at(64) != 0x500000001
        || u64_at(72) != 0
        || u64_at(80) != base as u64
        || u64_at(96) != u64_at(104)
        || u64_at(120) != 0x600000001
        || u64_at(136) != (base + LIMIT) as u64
    {
        return None;
    }
    let text_len = u64_at(96) as usize;
    let offset = u64_at(128) as usize;
    let size = u64_at(152) as usize;
    if text_len < 4100
        || text_len > offset
        || offset % 4096 != 0
        || size > u64_at(160) as usize
        || u64_at(160) > capacity as u64
    {
        return None;
    }
    let data = bytes[..end].get(offset..offset.checked_add(size)?)?;
    let field = &bytes[end..end + 16];
    let len = field.iter().position(|&b| b == 0).unwrap_or(16);
    let name = &field[..len];
    if !(if library {
        library_name(name)
    } else {
        valid_name(name)
    }) || field[len..].iter().any(|&b| b != 0)
    {
        return None;
    }
    let dynamic = if dynamic {
        let d = elf64::Dynamic::parse(
            &bytes[..text_len],
            data,
            u64_at(160) as usize,
            base,
            if library { BASE + SPLIT } else { 0 },
            name,
        )?;
        if (!library && d.needed().next().is_none()) || d.needed().any(|s| !library_name(s)) {
            return None;
        }
        Some(d)
    } else {
        None
    };
    Some(Image {
        text: &bytes[..text_len],
        dynamic,
        size: bytes.len(),
        memory: u64_at(160) as usize,
        name,
        generation: u64_at(end + 16),
        data,
        text_len,
    })
}

const MAX: usize = 8;
pub const CAP: usize = LIMIT - SPLIT;
pub const TLS_BYTES: usize = (MAX + 1) * 4096;
#[derive(Clone, Copy, Default)]
struct Slot {
    at: usize,
    size: usize,
    handle: u32,
    refs: u32,
}
#[derive(Clone, Copy, Default)]
pub struct Registry {
    slots: [Slot; MAX],
    count: usize,
    pub used: usize,
    next: u32,
    global: u8,
}

pub struct Windows<'a> {
    // Only the unused tails are borrowed while an application is running.
    pub code: &'a mut [u8],
    pub data: &'a mut [u8],
    pub tls: &'a mut [u8],
}

type Modules<'a> = [Option<Image<'a>>; MAX];
fn find(modules: &Modules<'_>, name: &[u8]) -> Option<usize> {
    modules
        .iter()
        .position(|m| m.as_ref().is_some_and(|m| m.name == name))
}

fn scope(modules: &Modules<'_>, start: usize) -> Option<([usize; MAX], usize)> {
    let mut order = [start; MAX];
    let mut n = 1;
    let mut i = 0;
    while i < n {
        for name in modules[order[i]].as_ref()?.dynamic.as_ref()?.needed() {
            let slot = find(modules, name)?;
            if !order[..n].contains(&slot) {
                order[n] = slot;
                n += 1;
            }
        }
        i += 1;
    }
    Some((order, n))
}

impl Registry {
    fn modules<'a>(&self, cache: &'a [u8]) -> Option<Modules<'a>> {
        let mut modules = [const { None }; MAX];
        for (i, s) in self.slots[..self.count].iter().enumerate() {
            let mut image = parse(cache.get(s.at..s.at + s.size)?)?;
            image.dynamic.as_mut()?.rebase(s.at, i);
            modules[i] = Some(image);
        }
        Some(modules)
    }

    pub fn close(&mut self, handle: u32) -> Option<()> {
        let s = self.slots[..self.count]
            .iter_mut()
            .find(|s| s.handle == handle && s.refs > 0)?;
        s.refs -= 1;
        Some(())
    }

    pub fn symbol(&self, cache: &[u8], handle: u32, key: &[u8], tp: usize) -> Option<usize> {
        let start = self.slots[..self.count]
            .iter()
            .position(|s| s.handle == handle && s.refs > 0)?;
        let modules = self.modules(cache)?;
        let (order, n) = scope(&modules, start)?;
        order[..n].iter().find_map(|&i| {
            let d = modules[i].as_ref()?.dynamic.as_ref()?;
            d.lookup(key).or_else(|| d.tls_lookup(key)?.checked_add(tp))
        })
    }

    // Stage a complete graph transaction. A failed open cannot change live
    // slots or pointers. The next attempt overwrites the unpublished tail.
    pub fn open(
        &mut self,
        cache: &mut [u8],
        windows: Windows<'_>,
        app: Option<(&Image<'_>, &mut [u8])>,
        name: &[u8],
        mode: u32,
        mut fetch: impl FnMut(&[u8], &mut [u8]) -> Option<(usize, usize)>,
    ) -> Option<u32> {
        if app.is_none()
            && (!library_name(name)
                || !matches!(mode & 3, 1 | 2)
                || mode & 12 == 12
                || mode & !15 != 0)
        {
            return None;
        }
        let mut next = *self;
        let (old, mut free) = cache.split_at_mut_checked(self.used)?;
        let mut modules = self.modules(old)?;
        let root = app.as_ref().and_then(|(a, _)| a.dynamic.as_ref());
        let mut parent = self.count;
        // Discover the roots and then each new module's edges in BFS order.
        loop {
            let edges = if parent == self.count {
                root
            } else {
                modules[parent - 1].as_ref()?.dynamic.as_ref()
            };
            let first = (parent == self.count && app.is_none()).then_some(name);
            for dep in first
                .into_iter()
                .chain(edges.map(|d| d.needed()).into_iter().flatten())
            {
                if find(&modules, dep).is_some() {
                    continue;
                }
                let i = next.count;
                let slot = next.slots.get_mut(i)?;
                let (size, memory) = fetch(dep, free)?;
                if size.max(memory) > free.len() {
                    return None;
                }
                let reserved = size.max(memory).next_multiple_of(4096);
                let (file, rest) = free.split_at_mut_checked(reserved)?;
                free = rest;
                let mut m = parse(&file[..size])?;
                if m.name != dep || m.memory != memory {
                    return None;
                }
                slot.at = next.used;
                slot.size = size;
                m.dynamic.as_mut()?.rebase(slot.at, i);
                next.used += reserved;
                modules[i] = Some(m);
                next.count += 1;
            }
            if parent == next.count {
                break;
            }
            parent += 1;
        }
        let mut visible = self.global;
        let handle = if app.is_some() {
            visible = ((1u16 << next.count) - 1) as u8;
            next.global = visible;
            0
        } else {
            let start = find(&modules, name)?;
            let (order, n) = scope(&modules, start)?;
            for &i in &order[..n] {
                visible |= 1 << i
            }
            if mode & 4 != 0 {
                next.global = visible
            }
            let slot = &mut next.slots[start];
            if slot.refs == 0 {
                next.next = next.next.checked_add(1).filter(|v| *v <= i32::MAX as u32)?;
                slot.handle = next.next;
            }
            slot.refs = slot.refs.checked_add(1)?;
            slot.handle
        };
        let resolve = |key: &[u8]| {
            root.and_then(|d| d.lookup(key)).or_else(|| {
                modules.iter().enumerate().find_map(|(i, m)| {
                    if visible & (1 << i) == 0 {
                        return None;
                    }
                    m.as_ref()?.dynamic.as_ref()?.lookup(key)
                })
            })
        };
        if let Some((_, data)) = app {
            root?.relocate(data, resolve)?
        }
        for i in self.count..next.count {
            let m = modules[i].as_ref()?;
            let at = next.slots[i].at - self.used;
            let data = windows.data.get_mut(at..at + m.memory)?;
            data.fill(0);
            data[..m.data.len()].copy_from_slice(m.data);
            let d = m.dynamic.as_ref()?;
            let tls_at = (i - self.count) * 4096;
            let page = windows.tls.get_mut(tls_at..tls_at + 4096)?;
            page.fill(0);
            page[..d.tls_init.len()].copy_from_slice(d.tls_init);
            d.relocate(data, resolve)?;
        }
        if next.count > self.count {
            windows.code.fill(0);
            for i in self.count..next.count {
                let m = modules[i].as_ref()?;
                let at = next.slots[i].at - self.used;
                windows
                    .code
                    .get_mut(at..at + m.text_len)?
                    .copy_from_slice(m.text);
            }
        }
        *self = next;
        Some(handle)
    }

    pub fn tls_used(&self) -> usize {
        (self.count + 1) * 4096
    }
}
