use dcpu32::elf::{Image, Layout, LoadOptions, PROFILE_FLAGS};

const BASE: u32 = 0x400000;
const SP: u32 = 0x80000000;
const RX: u32 = 5;
const RW: u32 = 6;
const HEAD: usize = 52;
const PH: usize = 32;

fn put(bytes: &mut [u8], off: usize, w: u32) {
    bytes[off..off + 4].copy_from_slice(&w.to_le_bytes());
}
fn word(bytes: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap())
}
fn load(va: u32, file_size: u32, mem_size: u32, rights: u32) -> [u32; 8] {
    [
        1,
        0x1000 + va % 4096,
        va,
        0,
        file_size,
        mem_size,
        rights,
        4096,
    ]
}
fn image(entry: u32, headers: &[[u32; 8]]) -> Vec<u8> {
    let mut b = vec![0u8; 0x2000];
    b[..9].copy_from_slice(b"\x7fELF\x01\x01\x01\x00\x00");
    for (i, w) in [(16, 2u16), (40, 52), (42, 32), (44, headers.len() as u16)] {
        b[i..i + 2].copy_from_slice(&w.to_le_bytes());
    }
    for (i, w) in [(20, 1), (24, entry), (28, 52), (36, PROFILE_FLAGS)] {
        put(&mut b, i, w);
    }
    for (i, ph) in headers.iter().enumerate() {
        for (j, w) in ph.iter().copied().enumerate() {
            put(&mut b, HEAD + PH * i + 4 * j, w);
        }
    }
    b
}
fn validate(bytes: &[u8]) -> Result<Layout<'_>, dcpu32::elf::LoadError> {
    Image::parse(bytes)?.validate(&LoadOptions::new(SP))
}
const CODE: [u32; 8] = [1, 0x1000, BASE, 0, 4, 8, RX, 4096];

#[test]
fn parses_profile_and_length_checked_header_table() {
    let mut b = image(BASE, &[[0; 8], CODE]);
    put(&mut b, 32, 0xffff_ffff); // section table is ignored
    put(&mut b, HEAD + PH + 12, 0xffff_ffff); // p_paddr ignored
    assert_eq!(validate(&b).unwrap().segments().len(), 1);
    for index in [0, 4, 5, 6, 7, 8, 16, 18, 20, 36, 40, 42] {
        let mut bad = b.clone();
        bad[index] ^= 1;
        assert!(Image::parse(&bad).is_err(), "header byte {index}");
    }
    for count in [0u16, 65535] {
        b[44..46].copy_from_slice(&count.to_le_bytes());
        assert!(Image::parse(&b).is_err());
    }
    let mut b = image(BASE, &[CODE]);
    assert!(Image::parse(&b[..51]).is_err());
    assert!(Image::parse(&b[..HEAD + PH - 1]).is_err());
    put(&mut b, 28, u32::MAX);
    assert!(Image::parse(&b).is_err());
    assert!(validate(&image(BASE, &[[2; 8], CODE])).is_err());
}

#[test]
fn only_complete_file_backed_instructions_are_entry_points() {
    let mut b = image(BASE, &[CODE, load(BASE + 4096, 2, 8, RW)]);
    b[4096..4100].copy_from_slice(b"code");
    let l = validate(&b).unwrap();
    let (code, data) = (&l.segments()[0], &l.segments()[1]);
    assert_eq!(
        (
            l.entry(),
            code.va,
            code.file,
            code.mem_len,
            code.page_flags()
        ),
        (BASE, BASE, &b"code"[..], 8, 10)
    );
    assert_eq!(
        (data.file.len(), data.mem_len, data.page_flags()),
        (2, 8, 6)
    );
    for (entry, ph) in [
        (BASE + 4, CODE),             // BSS
        (BASE + 2, CODE),             // unaligned
        (BASE, load(BASE, 3, 8, RX)), // straddles file/BSS
        (BASE, load(BASE, 4, 4, 4)),  // lacks X
        (BASE, load(BASE, 9, 8, RX)), // filesz > memsz
    ] {
        assert!(validate(&image(entry, &[ph])).is_err());
    }
    assert!(validate(&b[..4099]).is_err()); // actual file was truncated
                                            // [0xfffffffc,2^32) contains one complete instruction.
    assert!(validate(&image(0xffff_fffc, &[load(0xffff_fffc, 4, 4, 1)])).is_ok());
    assert!(validate(&image(0xffff_fffc, &[load(0xffff_fffc, 4, 5, 1)])).is_err());
    // No mandatory null guard in the image format.
    assert!(validate(&image(0, &[load(0, 4, 4, RX)])).is_ok());
}

#[test]
fn alignment_and_permissions_hold_even_for_empty_loads() {
    for align in [0, 1, 2, 4096, 8192] {
        let mut s = CODE;
        s[7] = align;
        assert_eq!(validate(&image(BASE, &[s])).is_ok(), align != 8192);
    }
    for (mem, align, off) in [
        (0, 0, 0x1001),
        (0, 1, 0x1002),
        (4, 0, 0x1003),
        (4, 3, 0x1000),
    ] {
        let mut s = load(BASE + 4096, 0, mem, 4);
        s[7] = align;
        s[1] = off;
        assert!(validate(&image(BASE, &[CODE, s])).is_err());
    }
    for (elf, expected) in [
        (0, Some(0)),
        (1, Some(8)),
        (2, None),
        (3, None),
        (4, Some(2)),
        (5, Some(10)),
        (6, Some(6)),
        (7, None),
        (8, None),
    ] {
        let b = image(BASE, &[CODE, load(BASE + 4096, 0, 1, elf)]);
        assert_eq!(
            validate(&b).ok().map(|l| l.segments()[1].page_flags()),
            expected
        );
    }
}

#[test]
fn sorted_half_open_ranges_and_page_permissions() {
    let empty = load(BASE + 1, 0, 0, 4);
    let compatible = load(BASE + 8, 0, 2, RX);
    let b = image(BASE, &[CODE, empty, compatible]);
    assert!(validate(&b).is_ok());
    for invalid in [load(BASE + 7, 0, 2, RX), load(BASE + 8, 0, 2, RW)] {
        assert!(validate(&image(BASE, &[CODE, empty, invalid])).is_err());
    }
    assert!(validate(&image(BASE, &[compatible, CODE])).is_err());
    assert!(validate(&image(BASE, &[CODE, load(BASE + 4096, 0, 2, RW)])).is_ok());
    // An empty range at the first byte of the stack maps no pages.
    assert!(validate(&image(BASE, &[CODE, load(SP - 0x10000, 0, 0, RX)])).is_ok());
}

#[test]
fn stack_start_and_reserved_pages_cannot_alias() {
    let base_opts = LoadOptions::new(SP);
    let bottom = SP - base_opts.stack_size;
    for va in [bottom, SP - 4] {
        assert!(validate(&image(BASE, &[CODE, load(va, 0, 4, RW)])).is_err());
    }
    // First test an actual overlap, then disjoint bytes with incompatible rights.
    for (va, rights) in [(SP, RW), (SP + 0x200, RX)] {
        let file = image(BASE, &[CODE, load(va, 0, 1, rights)]);
        assert!(validate(&file)
            .unwrap()
            .start_block::<String>(&[], &[])
            .is_err());
    }
    let file = image(BASE, &[CODE, load(SP + 0x200, 0, 1, RW)]);
    assert!(validate(&file)
        .unwrap()
        .start_block::<String>(&[], &[])
        .is_ok());
    let file = image(BASE, &[CODE]);
    let img = Image::parse(&file).unwrap();
    for va in [BASE + 256, bottom + 1] {
        let mut opts = LoadOptions::new(SP);
        opts.reserved.push(u64::from(va)..u64::from(va) + 1);
        assert!(img.validate(&opts).is_err());
    }
    let mut opts = LoadOptions::new(SP);
    opts.reserved.push(u64::from(SP + 256)..u64::from(SP + 257));
    assert!(img
        .validate(&opts)
        .unwrap()
        .start_block::<String>(&[], &[])
        .is_err());
    let mut opts = LoadOptions::new(SP + 16);
    opts.stack_size = 16;
    let file = image(BASE, &[CODE, load(SP + 128, 0, 1, RX)]);
    assert!(Image::parse(&file).unwrap().validate(&opts).is_err());
    assert!(img.validate(&LoadOptions::new(SP + 1)).is_err());
    assert!(img.validate(&LoadOptions::new(16)).is_err());
}

#[test]
fn launch_contains_original_byte_strings_and_terminated_aligned_vectors() {
    let b = image(BASE, &[CODE]);
    let l = validate(&b).unwrap();
    let args: &[&[u8]] = &[b"p", b"\xffvalue", b""];
    let vars: &[&[u8]] = &[b"K=V"];
    let start = l.start_block(args, vars).unwrap();
    assert_eq!((start.block_va, start.sp), (SP, SP));
    let bytes = &start.bytes;
    assert_eq!((word(bytes, 0), word(bytes, 4)), (1, 3));
    for (i, group) in [(8, args), (12, vars)] {
        let array = (word(bytes, i) - SP) as usize;
        assert_eq!(array % 4, 0);
        for (k, s) in group.iter().enumerate() {
            let ptr = (word(bytes, array + 4 * k) - SP) as usize;
            assert_eq!(&bytes[ptr..ptr + s.len()], *s);
            assert_eq!(bytes[ptr + s.len()], 0);
        }
        assert_eq!(word(bytes, array + group.len() * 4), 0);
    }
    assert!(l.start_block(&["x\0y"], &[]).is_err());
    let empty = l.start_block::<String>(&[], &[]).unwrap().bytes;
    for i in [8, 12] {
        assert_eq!(word(&empty, (word(&empty, i) - SP) as usize), 0);
    }
}

#[test]
fn launch_can_end_exactly_at_four_gib_but_cannot_wrap() {
    let file = image(BASE, &[CODE]);
    let layout = Image::parse(&file)
        .unwrap()
        .validate(&LoadOptions::new(0xffff_ffe0))
        .unwrap();
    let exact = layout.start_block(&["abc"], &[]).unwrap();
    assert_eq!(
        u64::from(exact.block_va) + exact.bytes.len() as u64,
        1 << 32
    );
    assert_eq!(exact.bytes.last(), Some(&0));
    assert!(layout.start_block(&["abcd"], &[]).is_err());
}
