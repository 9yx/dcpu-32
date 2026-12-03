//! Validated ELF spans and relocation rules. The reader and memory adapter
//! stay outside this module so these rules can be tested on a host.

use super::Error;
use Error::{InvalidImage, UndefinedSymbol, Unsupported};

const HEADER: usize = 52;
const PHDR: usize = 32;
const SYM: usize = 16;
const RELA: usize = 12;
const PAGE: u32 = dcpu32_os_abi::vm::PAGE_SIZE;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const SHN_ABS: u16 = 0xfff1;

fn half(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn region(bytes: &[u8], offset: u32, length: u32) -> Result<&[u8], Error> {
    let end = offset.checked_add(length).ok_or(InvalidImage)?;
    bytes.get(offset as usize..end as usize).ok_or(InvalidImage)
}

fn page_top(end: u32) -> Result<u32, Error> {
    end.checked_add(PAGE - 1).map(|aligned| aligned & !(PAGE - 1)).ok_or(InvalidImage)
}

fn string(bytes: &[u8], offset: u32) -> Result<&[u8], Error> {
    let tail = bytes.get(offset as usize..).ok_or(InvalidImage)?;
    let end = tail.iter().position(|&b| b == 0).ok_or(InvalidImage)?;
    Ok(&tail[..end])
}

#[derive(Clone, Copy)]
pub(super) struct Segment {
    pub address: u32,
    pub size: u32,
    pub flags: u32,
    offset: u32,
    file_size: u32,
    align: u32,
}

impl Segment {
    fn new(ph: &[u8]) -> Self {
        Self {
            offset: word(ph, 4), address: word(ph, 8), file_size: word(ph, 16),
            size: word(ph, 20), flags: word(ph, 24), align: word(ph, 28),
        }
    }

    pub fn file<'a>(self, image: &'a Image<'_>) -> &'a [u8] {
        region(image.file, self.offset, self.file_size).unwrap()
    }

    fn covers(self, address: u32, length: u32, backed: bool) -> bool {
        let span = if backed { self.file_size } else { self.size };
        address.checked_sub(self.address).and_then(|start| start.checked_add(length))
            .is_some_and(|end| end <= span)
    }
}

#[cfg(target_arch = "dcpu32")]
pub(super) struct Address<'a> {
    pub base: u32,
    pub symbol: Option<(&'a [u8], u32)>,
}

pub(super) struct Image<'a> {
    file: &'a [u8],
    headers: &'a [u8],
    pub start: u32,
    pub end: u32,
    pub alignment: u32,
    tables: Tables<'a>,
    dynamic: &'a [u8],
}

impl<'a> Image<'a> {
    pub fn parse(file: &'a [u8]) -> Result<Self, Error> {
        let h = file.get(..HEADER).ok_or(InvalidImage)?;
        if &h[..9] != b"\x7fELF\x01\x01\x01\x00\x00"
            || half(h, 16) != 3 || half(h, 18) != 0 || word(h, 20) != 1
            || word(h, 24) != 0 || word(h, 36) != 0x4443_0102
            || half(h, 40) as usize != HEADER || half(h, 42) as usize != PHDR
        {
            return Err(InvalidImage);
        }
        let count = half(h, 44);
        if count == 0 || count == u16::MAX {
            return Err(InvalidImage);
        }
        let headers = region(file, word(h, 28), u32::from(count) * PHDR as u32)?;
        let mut start = None;
        let mut end = 0;
        let mut alignment = PAGE;
        let mut dynamic = None;
        for ph in headers.chunks_exact(PHDR) {
            let item = Segment::new(ph);
            match word(ph, 0) {
                0 => (),
                PT_LOAD => {
                    let bottom = item.address & !(PAGE - 1);
                    if item.size == 0 || item.file_size > item.size || !matches!(item.flags, 4 | 5 | 6)
                        || (item.align > 1 && !item.align.is_power_of_two())
                        || ((item.address ^ item.offset) & (item.align.max(PAGE) - 1)) != 0
                        || bottom < end
                    {
                        return Err(InvalidImage);
                    }
                    region(file, item.offset, item.file_size)?;
                    start.get_or_insert(bottom);
                    end = page_top(item.address.checked_add(item.size).ok_or(InvalidImage)?)?;
                    alignment = alignment.max(item.align);
                }
                PT_DYNAMIC if dynamic.is_none() => dynamic = Some(item),
                _ => return Err(Unsupported),
            }
        }
        let dynamic = dynamic.ok_or(InvalidImage)?;
        if dynamic.flags != 4 || dynamic.size != dynamic.file_size || dynamic.file_size % 8 != 0 {
            return Err(InvalidImage);
        }
        let mut image = Self {
            file, headers, start: start.ok_or(InvalidImage)?, end, alignment,
            tables: Tables::EMPTY, dynamic: region(file, dynamic.offset, dynamic.file_size)?,
        };
        let host = image.segments().find(|s| s.flags == 4 && s.covers(dynamic.address, dynamic.file_size, true))
            .ok_or(InvalidImage)?;
        if host.offset.checked_add(dynamic.address - host.address) != Some(dynamic.offset) {
            return Err(InvalidImage);
        }
        image.tables = Tables::parse(&image, image.dynamic)?;
        for name in image.needed() { name?; }
        Ok(image)
    }

    pub fn needed(&self) -> impl Iterator<Item = Result<&'a [u8], Error>> + use<'a> {
        let strings = self.tables.strings;
        self.dynamic.chunks_exact(8)
            .take_while(|entry| word(entry, 0) != 0)
            .filter(|entry| word(entry, 0) == 1)
            .map(move |entry| {
                let name = string(strings, word(entry, 4))?;
                if name.is_empty() { Err(InvalidImage) } else { Ok(name) }
            })
    }

    pub fn segments(&self) -> impl Iterator<Item = Segment> + '_ {
        self.headers.chunks_exact(PHDR).filter(|ph| word(ph, 0) == PT_LOAD).map(Segment::new)
    }

    fn read_only_bytes(&self, address: u32, length: u32) -> Result<&'a [u8], Error> {
        let segment = self.segments().find(|s| s.flags == 4 && s.covers(address, length, true))
            .ok_or(InvalidImage)?;
        let offset = segment.offset.checked_add(address - segment.address).ok_or(InvalidImage)?;
        region(self.file, offset, length)
    }

    fn value(&self, symbol: &Symbol, bias: u32) -> Result<u32, Error> {
        if symbol.section == SHN_ABS {
            return Ok(symbol.value);
        }
        if symbol.section >= 0xff00 {
            return Err(Unsupported);
        }
        let function = symbol.kind == 2;
        let length = if function { symbol.size.max(4) } else { symbol.size };
        if (function && symbol.value & 3 != 0) || !self.segments().any(|s| {
            (!function || s.flags == 5) && s.covers(symbol.value, length, function)
        }) {
            return Err(InvalidImage);
        }
        Ok(bias.wrapping_add(symbol.value))
    }

    pub fn lookup(&self, name: &[u8], bias: u32) -> Result<Option<u32>, Error> {
        if name.is_empty() { return Ok(None); }
        let mut hash = 0u32;
        for &byte in name {
            hash = (hash << 4).wrapping_add(u32::from(byte));
            let high = hash & 0xf000_0000;
            hash = (hash ^ (high >> 24)) & !high;
        }
        let bucket = hash % self.tables.buckets;
        let mut index = word(self.tables.hash, 8 + bucket as usize * 4);
        for _ in 0..self.tables.symbol_count {
            if index == 0 { return Ok(None); }
            let symbol = self.tables.symbol(index)?;
            if symbol.section != 0 && matches!(symbol.bind, 1 | 2)
                && matches!(symbol.visibility, 0 | 3) && string(self.tables.strings, symbol.name)? == name
            {
                return self.value(&symbol, bias).map(Some);
            }
            index = word(self.tables.hash, 8 + ((self.tables.buckets + index) as usize * 4));
        }
        Err(InvalidImage)
    }

    #[cfg(target_arch = "dcpu32")]
    pub fn describe(&self, address: u32, bias: u32) -> Result<Option<Address<'a>>, Error> {
        if !self.segments().any(|segment| segment.covers(address.wrapping_sub(bias), 1, false)) {
            return Ok(None);
        }
        let mut nearest = None;
        for index in 1..self.tables.symbol_count {
            let symbol = self.tables.symbol(index)?;
            if symbol.section == 0 || symbol.section == SHN_ABS || symbol.name == 0 {
                continue;
            }
            let value = self.value(&symbol, bias)?;
            if value <= address && nearest.is_none_or(|(_, previous)| value > previous) {
                let name = string(self.tables.strings, symbol.name)?;
                nearest = Some((name, value));
            }
        }
        Ok(Some(Address { base: bias.wrapping_add(self.start), symbol: nearest }))
    }

    pub fn relocate(
        &self, memory: &mut [u8], bias: u32, mut resolve: impl FnMut(&[u8], bool) -> Option<u32>,
    ) -> Result<(), Error> {
        if memory.len() != (self.end - self.start) as usize {
            return Err(InvalidImage);
        }
        for item in self.tables.relocations.chunks_exact(RELA) {
            let address = word(item, 0);
            let info = word(item, 4);
            let kind = info & 0xff;
            let index = info >> 8;
            let addend = word(item, 8);
            let segment = self.segments().find(|s| s.covers(address, 4, false)).ok_or(InvalidImage)?;
            if address & 3 != 0 || (segment.flags != 6 && !self.tables.textrel) {
                return Err(InvalidImage);
            }
            let base = match kind {
                6..=8 if index == 0 => bias,
                2 | 3 if index == 0 => 0,
                1..=5 if index != 0 => {
                    let symbol = self.tables.symbol(index)?;
                    if symbol.section != 0 {
                        let own = self.value(&symbol, bias)?;
                        if !self.tables.symbolic && matches!(symbol.bind, 1 | 2) && symbol.visibility == 0 {
                            resolve(string(self.tables.strings, symbol.name)?, true).unwrap_or(own)
                        } else {
                            own
                        }
                    } else {
                        if !matches!(symbol.bind, 1 | 2) || symbol.visibility != 0 {
                            return Err(InvalidImage);
                        }
                        match resolve(string(self.tables.strings, symbol.name)?, false) {
                            Some(value) => value,
                            None if symbol.bind == 2 => 0,
                            None => return Err(UndefinedSymbol),
                        }
                    }
                }
                _ => return Err(Unsupported),
            };
            let value = base.wrapping_add(addend);
            let offset = (address - self.start) as usize;
            let previous = word(memory, offset);
            let patched = match kind {
                1 | 6 => value,
                2 | 3 => {
                    let pc = bias.wrapping_add(address).wrapping_add(4);
                    let displacement = value.wrapping_sub(pc) as i32;
                    let width = if kind == 2 { 26 } else { 18 };
                    let limit = 1 << (width - 1);
                    if displacement % 4 != 0 || !(-limit..limit).contains(&(displacement / 4)) {
                        return Err(InvalidImage);
                    }
                    let mask = (1 << width) - 1;
                    previous & !mask | ((displacement / 4) as u32 & mask)
                }
                4 | 7 => previous & !0x003f_ffff | value >> 10,
                5 | 8 => previous & !0x3ff | value & 0x3ff,
                _ => unreachable!(),
            };
            memory[offset..offset+4].copy_from_slice(&patched.to_le_bytes());
        }
        Ok(())
    }
}

#[derive(Default)]
struct Tags {
    hash: Option<u32>,
    strings: Option<u32>,
    symbols: Option<u32>,
    str_size: Option<u32>,
    sym_entry: Option<u32>,
    rela: Option<u32>,
    rela_size: Option<u32>,
    rela_entry: Option<u32>,
    soname: Option<u32>,
    textrel: bool,
    symbolic: bool,
}

struct Tables<'a> {
    strings: &'a [u8],
    symbols: &'a [u8],
    hash: &'a [u8],
    buckets: u32,
    symbol_count: u32,
    relocations: &'a [u8],
    textrel: bool,
    symbolic: bool,
}

struct Symbol {
    name: u32,
    value: u32,
    size: u32,
    bind: u8,
    kind: u8,
    visibility: u8,
    section: u16,
}

impl<'a> Tables<'a> {
    const EMPTY: Self = Self {
        strings: &[], symbols: &[], hash: &[], buckets: 0, symbol_count: 0, relocations: &[],
        textrel: false, symbolic: false,
    };

    fn parse(image: &Image<'a>, bytes: &[u8]) -> Result<Self, Error> {
        let mut tags = Tags::default();
        let mut ended = false;
        for entry in bytes.chunks_exact(8) {
            let value = word(entry, 4);
            let field = match word(entry, 0) {
                0 => { ended = true; break; }
                1 => continue, // DT_NEEDED is inspected in file order.
                4 => &mut tags.hash,
                5 => &mut tags.strings,
                6 => &mut tags.symbols,
                7 => &mut tags.rela,
                8 => &mut tags.rela_size,
                9 => &mut tags.rela_entry,
                10 => &mut tags.str_size,
                11 => &mut tags.sym_entry,
                14 => &mut tags.soname,
                16 => { tags.symbolic = true; continue; }
                22 => { tags.textrel = true; continue; }
                _ => return Err(Unsupported),
            };
            if field.replace(value).is_some() { return Err(InvalidImage); }
        }
        if !ended || tags.sym_entry != Some(SYM as u32) {
            return Err(InvalidImage);
        }
        let address = tags.hash.ok_or(InvalidImage)?;
        let hash_header = image.read_only_bytes(address, 8)?;
        let buckets = word(hash_header, 0);
        let symbol_count = word(hash_header, 4);
        if buckets == 0 || symbol_count == 0 {
            return Err(InvalidImage);
        }
        let hash_words = buckets.checked_add(symbol_count).and_then(|words| words.checked_add(2)).ok_or(InvalidImage)?;
        let hash = image.read_only_bytes(address, hash_words.checked_mul(4).ok_or(InvalidImage)?)?;
        let strings = image.read_only_bytes(tags.strings.ok_or(InvalidImage)?, tags.str_size.ok_or(InvalidImage)?)?;
        let symbols = image.read_only_bytes(tags.symbols.ok_or(InvalidImage)?, symbol_count.checked_mul(SYM as u32).ok_or(InvalidImage)?)?;
        if strings.first() != Some(&0) || strings.last() != Some(&0) || symbols[..SYM] != [0; SYM] {
            return Err(InvalidImage);
        }
        if let Some(name) = tags.soname { string(strings, name)?; }
        let relocations = match (tags.rela, tags.rela_size, tags.rela_entry) {
            (None, None, None) => &[],
            (Some(address), Some(length), Some(entry)) if entry == RELA as u32 && length % entry == 0 =>
                image.read_only_bytes(address, length)?,
            _ => return Err(InvalidImage),
        };
        Ok(Self {
            strings, symbols, hash, buckets, symbol_count, relocations,
            textrel: tags.textrel, symbolic: tags.symbolic,
        })
    }

    fn symbol(&self, index: u32) -> Result<Symbol, Error> {
        if index >= self.symbol_count {
            return Err(InvalidImage);
        }
        let at = index as usize * SYM;
        let bytes = &self.symbols[at..at+SYM];
        let kind = bytes[12] & 15;
        if kind > 2 {
            return Err(Unsupported);
        }
        Ok(Symbol {
            name: word(bytes, 0), value: word(bytes, 4), size: word(bytes, 8),
            bind: bytes[12] >> 4, kind, visibility: bytes[13] & 3, section: half(bytes, 14),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DYNAMIC: usize = 0x3100;
    const HASH: usize = 0x3040;
    const RELOCATIONS: usize = 0x3080;

    fn put(bytes: &mut [u8], at: usize, value: u32) {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn fields(bytes: &mut [u8], offset: usize, values: &[u32]) {
        for (i, &v) in values.iter().enumerate() { put(bytes, offset + i * 4, v); }
    }

    fn fixture() -> [u8; 0x3200] {
        let mut file = [0; 0x3200];
        file[..9].copy_from_slice(b"\x7fELF\x01\x01\x01\x00\x00");
        fields(&mut file, 16, &[3, 1, 0, HEADER as u32]);
        put(&mut file, 36, 0x4443_0102);
        fields(&mut file, 40, &[(PHDR as u32) << 16 | HEADER as u32, 4]);
        for (index, ph) in [
            [1, 0x1000, 0x1000, 0, 8, 8, 5, PAGE],
            [1, 0x2000, 0x2000, 0, 0, 16, 6, PAGE],
            [1, 0x3000, 0x3000, 0, 0x200, 0x200, 4, PAGE],
            [2, DYNAMIC as u32, DYNAMIC as u32, 0, 80, 80, 4, 4],
        ].iter().enumerate() {
            fields(&mut file, HEADER + index * PHDR, ph);
        }
        fields(&mut file, 0x1000, &[0x5800_0000, 0x5000_0000]);
        let strings = b"\0entry\0hook\0";
        file[0x3000..0x3000 + strings.len()].copy_from_slice(strings);
        fields(&mut file, 0x3020, &[1, 0x1000, 8, 0x0001_0012, 7, 0, 0, 0x10]);
        fields(&mut file, HASH, &[1, 3, 1, 0, 2, 0]);
        fields(&mut file, RELOCATIONS, &[0x1000, 7, 0x2000, 0x1004, 8, 0x2000, 0x2000, 6, 0x1000, 0x2004, (2 << 8) | 1, 7]);
        fields(&mut file, DYNAMIC, &[
            4, HASH as u32, 5, 0x3000, 6, 0x3010, 7, RELOCATIONS as u32, 8, 48, 9, 12,
            10, strings.len() as u32, 11, 16, 22, 0, 0, 0,
        ]);
        file
    }

    #[test]
    fn resolves_imports_and_patches_only_the_defined_instruction_fields() {
        let file = fixture();
        let image = Image::parse(&file).unwrap();
        assert_eq!((image.start, image.end, image.alignment), (0x1000, 0x4000, PAGE));
        let mut memory = [0; 0x3000];
        for segment in image.segments() {
            let at = (segment.address - image.start) as usize;
            let source = segment.file(&image);
            memory[at..at + source.len()].copy_from_slice(source);
        }
        let bias = 0x4000_0000;
        assert_eq!(image.relocate(&mut memory, bias, |_, _| None), Err(UndefinedSymbol));
        image.relocate(&mut memory, bias, |name, _| (name == b"hook").then_some(0x7000)).unwrap();
        assert_eq!(image.lookup(b"entry", bias), Ok(Some(0x4000_1000)));
        assert_eq!(image.lookup(b"hook", bias), Ok(None));
        assert_eq!(word(&memory, 0), 0x5800_0000 | (0x4000_2000 >> 10));
        assert_eq!(word(&memory, 4), 0x5000_0000);
        assert_eq!(word(&memory, 0x1000), 0x4000_1000);
        assert_eq!(word(&memory, 0x1004), 0x7007);
    }

    #[test]
    fn reads_needed_names_in_order_and_rejects_bad_string_offsets() {
        let mut file = fixture();
        file.copy_within(DYNAMIC..DYNAMIC + 80, DYNAMIC + 16);
        fields(&mut file, HEADER + 3 * PHDR + 16, &[96, 96]);
        fields(&mut file, DYNAMIC, &[1, 7, 1, 1]);
        let image = Image::parse(&file).unwrap();
        let mut names = image.needed();
        assert_eq!(names.next(), Some(Ok(b"hook".as_slice())));
        assert_eq!(names.next(), Some(Ok(b"entry".as_slice())));
        assert_eq!(names.next(), None);
        drop(names);
        put(&mut file, DYNAMIC + 12, 0xffff_ffff);
        assert!(matches!(Image::parse(&file), Err(InvalidImage)));
    }

    #[test]
    fn rejects_bad_spans_cycles_and_nonwritable_fixups_without_textrel() {
        let original = fixture();
        for (offset, value) in [
            (HEADER + PHDR + 8, 0x1000), // Overlapping load pages.
            (HEADER + 3 * PHDR + 4, 0x3180), // PT_DYNAMIC disagrees with PT_LOAD.
            (HASH + 4, u32::MAX), // Overflowing hash table dimensions.
        ] {
            let mut file = original;
            put(&mut file, offset, value);
            assert!(matches!(Image::parse(&file), Err(InvalidImage)));
        }
        let mut file = original;
        put(&mut file, HASH + 20, 1);
        assert_eq!(Image::parse(&file).unwrap().lookup(b"absent", 0), Err(InvalidImage));
        let mut file = original;
        fields(&mut file, DYNAMIC + 64, &[0, 0]);
        let mut memory = [0; 0x3000];
        assert_eq!(Image::parse(&file).unwrap().relocate(&mut memory, 0, |_, _| None), Err(InvalidImage));
    }
}
