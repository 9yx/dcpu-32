//! Eager AArch64 binding for the tablet's two-segment ELF64 profile.
//! All table references borrow the original file, never relocated memory.
use core::ops::Range;

fn span(bytes: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    bytes.get(at..at.checked_add(len)?)
}
fn word(bytes: &[u8], at: usize) -> Option<usize> {
    Some(
        u64::from_le_bytes(span(bytes, at, 8)?.try_into().ok()?)
            .try_into()
            .ok()?,
    )
}
fn index(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(span(bytes, at, 4)?.try_into().ok()?) as usize)
}
fn string(bytes: &[u8], at: usize) -> Option<&[u8]> {
    let s = bytes.get(at..)?;
    let len = s.iter().position(|&b| b == 0)?;
    (len != 0).then_some(&s[..len])
}

pub struct Dynamic<'a> {
    entries: &'a [u8],
    pub tls_init: &'a [u8],
    tls_size: usize,
    tls_offset: usize,
    symbols: &'a [u8],
    strings: &'a [u8],
    rela: &'a [u8],
    plt: &'a [u8],
    rx: Range<usize>,
    rw: Range<usize>,
    bias: usize,
}

impl<'a> Dynamic<'a> {
    pub fn parse(
        text: &'a [u8],
        data: &'a [u8],
        mem: usize,
        base: usize,
        bias: usize,
        name: &[u8],
    ) -> Option<Self> {
        // The third PHDR must describe the very same bytes by file and virtual address.
        let ph = span(text, 176, 56)?;
        let rw = word(text, 136)?;
        let at = word(ph, 8)?.checked_sub(word(text, 128)?)?;
        let size = word(ph, 32)?;
        if word(ph, 0)? != 0x600000002
            || at % 8 != 0
            || word(ph, 16)? != rw.checked_add(at)?
            || size != word(ph, 40)?
            || size % 16 != 0
            || size > 1024
        {
            return None;
        }
        // Each library owns one aligned page relative to TPIDR_EL0.
        let (tls_init, tls_size) = if text[56] == 4 {
            let tls = span(text, 232, 56)?;
            if word(tls, 0)? != 0x400000007 {
                return None;
            }
            let len = word(tls, 32)?;
            let mem = word(tls, 40)?;
            let align = word(tls, 48)?;
            if mem == 0 {
                if len != 0 {
                    return None;
                }
                (&data[..0], 0)
            } else {
                let start = word(tls, 8)?.checked_sub(word(text, 128)?)?;
                if base != 0
                    || len > mem
                    || mem > 4096
                    || !align.is_power_of_two()
                    || align > 4096
                    || start % align != 0
                    || word(tls, 16)? != rw.checked_add(start)?
                {
                    return None;
                }
                (span(data, start, len)?, mem)
            }
        } else {
            (&data[..0], 0)
        };
        let mut tags = [None; 24];
        let mut terminated = false;
        let entries = span(data, at, size)?;
        for pair in entries.chunks_exact(16) {
            let tag = word(pair, 0)?;
            let value = word(pair, 8)?;
            match tag {
                0 => {
                    terminated = true;
                    break;
                }
                1 => (),
                30 if value == 16 && tls_size != 0 => (), // DF_STATIC_TLS
                2..=11 | 14 | 20 | 21 | 23 => {
                    if tags[tag].replace(value).is_some() {
                        return None;
                    }
                }
                // DT_RELACOUNT is only an optimization. Every entry is checked below.
                0x6fff_fff9 => (),
                _ => return None,
            }
        }
        if !terminated || tags[11] != Some(24) {
            return None;
        }
        let table = |addr: usize, len| span(text, addr.checked_sub(base)?, len);
        let strings = table(tags[5]?, tags[10]?)?;
        let hash = table(tags[4]?, 8)?;
        let count = index(hash, 4)?;
        if !(1..=4096).contains(&count) || strings.first() != Some(&0) || strings.last() != Some(&0)
        {
            return None;
        }
        let symbols = table(tags[6]?, count * 24)?;
        match (base, tags[14]) {
            (0, Some(id)) if string(strings, id)? == name => (),
            (0, _) | (_, Some(_)) => return None,
            _ => (),
        }
        let relocations = |addr, len, kind, expected| match (addr, len, kind) {
            (None, None, None) => Some(&[][..]),
            (Some(addr), Some(len), Some(k))
                if k == expected && len % 24 == 0 && len <= 4096 * 24 =>
            {
                table(addr, len)
            }
            _ => None,
        };
        let image = Self {
            entries,
            tls_init,
            tls_size,
            tls_offset: 0,
            symbols,
            strings,
            rela: relocations(tags[7], tags[8], tags[9], 24)?,
            plt: relocations(tags[23], tags[2], tags[20], 7)?,
            rx: base..base.checked_add(text.len())?,
            rw: rw..rw.checked_add(mem)?,
            bias,
        };
        // Validate every string before exposing the dependency iterator.
        for pair in entries.chunks_exact(16).take_while(|p| p[0] != 0) {
            if word(pair, 0)? == 1 {
                string(strings, word(pair, 8)?)?;
            }
        }
        // Check even at installation, when the dependency may not be present yet.
        image.visit(|_, _, _| Some(()))?;
        Some(image)
    }

    pub fn needed(&self) -> impl Iterator<Item = &'a [u8]> + 'a {
        let strings = self.strings;
        self.entries
            .chunks_exact(16)
            .take_while(|p| p[0] != 0)
            .filter_map(move |p| {
                if word(p, 0)? == 1 {
                    string(strings, word(p, 8)?)
                } else {
                    None
                }
            })
    }

    pub fn rebase(&mut self, offset: usize, slot: usize) {
        self.tls_offset = (slot + 1) * 4096;
        self.bias += offset;
    }

    fn symbol(&self, i: usize) -> Option<(&'a [u8], Option<usize>)> {
        let s = span(self.symbols, i.checked_mul(24)?, 24)?;
        let name = string(self.strings, index(s, 0)?)?;
        let section = u16::from_le_bytes([s[6], s[7]]);
        let value = word(s, 8)?;
        let len = word(s, 16)?;
        // Global default-visible functions and objects only. No TLS, IFUNC or special indices.
        if !matches!(s[4], 0x10..=0x12) || s[5] != 0 || section >= 0xff00 {
            return None;
        }
        if section == 0 {
            return (value == 0 && self.needed().next().is_some()).then_some((name, None));
        }
        let region = if self.rx.contains(&value) {
            &self.rx
        } else {
            &self.rw
        };
        if !region.contains(&value)
            || len > region.end - value
            || (s[4] == 0x12 && (value % 4 != 0 || !self.rx.contains(&value)))
        {
            return None;
        }
        Some((name, Some(self.bias.checked_add(value)?)))
    }

    fn tls_symbol(&self, i: usize) -> Option<(&'a [u8], usize)> {
        let s = span(self.symbols, i.checked_mul(24)?, 24)?;
        let section = u16::from_le_bytes([s[6], s[7]]);
        let at = word(s, 8)?;
        if s[4] != 0x16
            || s[5] != 0
            || !(1..0xff00).contains(&section)
            || at >= self.tls_size
            || word(s, 16)? > self.tls_size - at
        {
            return None;
        }
        Some((string(self.strings, index(s, 0)?)?, at))
    }

    pub fn tls_lookup(&self, name: &[u8]) -> Option<usize> {
        (1..self.symbols.len() / 24)
            .filter_map(|i| self.tls_symbol(i))
            .find_map(|(key, at)| (key == name).then_some(self.tls_offset + at))
    }
    pub fn lookup(&self, name: &[u8]) -> Option<usize> {
        for i in 1..self.symbols.len() / 24 {
            if self.symbols[i * 24 + 4] == 0x16 {
                continue;
            }
            let (key, address) = self.symbol(i)?;
            if key == name && address.is_some() {
                return address;
            }
        }
        None
    }

    fn visit(
        &self,
        mut apply: impl FnMut(usize, Option<&[u8]>, usize) -> Option<()>,
    ) -> Option<()> {
        for (entries, plt) in [(self.rela, false), (self.plt, true)] {
            for r in entries.chunks_exact(24) {
                let target = word(r, 0)?;
                let kind = index(r, 8)?;
                let sym = index(r, 12)?;
                let addend = word(r, 16)?;
                if kind == 0 {
                    continue;
                }
                if target % 8 != 0
                    || target < self.rw.start
                    || target.checked_add(8)? > self.rw.end
                    || plt != (kind == 1026)
                {
                    return None;
                }
                let offset = target - self.rw.start;
                match kind {
                    // Initial-exec TLS, definitions local to this module.
                    1030 => {
                        let at = if sym == 0 { 0 } else { self.tls_symbol(sym)?.1 };
                        let offset_in_tls = at.wrapping_add(addend);
                        if offset_in_tls >= self.tls_size {
                            return None;
                        }
                        apply(offset, None, self.tls_offset + offset_in_tls)?
                    }
                    // R_AARCH64_RELATIVE = B + A
                    1027 if sym == 0 => apply(offset, None, self.bias.wrapping_add(addend))?,
                    // ABS64, GLOB_DAT and JUMP_SLOT = S + A
                    257 | 1025 | 1026 => {
                        let (key, address) = self.symbol(sym)?;
                        match address {
                            Some(s) => apply(offset, None, s.wrapping_add(addend))?,
                            None => apply(offset, Some(key), addend)?,
                        }
                    }
                    _ => return None,
                }
            }
        }
        Some(())
    }
    pub fn relocate(
        &self,
        data: &mut [u8],
        resolve: impl Fn(&[u8]) -> Option<usize>,
    ) -> Option<()> {
        self.visit(|offset, key, addend| {
            let value = match key {
                Some(name) => resolve(name)?.wrapping_add(addend),
                None => addend,
            };
            data.get_mut(offset..offset + 8)?
                .copy_from_slice(&value.to_le_bytes());
            Some(())
        })
    }
}
