//! Exercise the guest parser on each actual output and damaged copies.
mod executable;
fn main() {
    let dir = std::env::args_os().nth(1).unwrap();
    let mut count = 0;
    for name in std::env::args().skip(2) {
        let mut bytes = std::fs::read(std::path::Path::new(&dir).join(&name)).unwrap();
        let image = executable::parse(&bytes).unwrap();
        assert_eq!(image.name, name.as_bytes());
        assert_eq!(image.size, bytes.len());
        if name == "cksum" {
            let library = std::path::Path::new(&dir).join("libcrc.so");
            if library.exists() {
                check_link(&bytes, &std::fs::read(library).unwrap())
            }
        }
        assert!(image.generation > 0 && image.text_len > 4096 && !image.data.is_empty());
        assert!(executable::parse(&bytes[1..]).is_none());
        for pos in [0, 4, 18, 24, 56, 68, 124, 135, 159, 167, bytes.len() - 56] {
            bytes[pos] ^= 0x80;
            assert!(executable::parse(&bytes).is_none(), "{name} at {pos}");
            bytes[pos] ^= 0x80;
        }
        count += 1;
    }
    assert!(count > 0);
    println!("Verified {count} ELF files and rejected damaged variants");
}

// Exercise the actual lld tables. Recast the single PLT entry as .rela.dyn
// to check the other supported AArch64 encodings with the same import.
fn check_link(app: &[u8], library: &[u8]) {
    let provider = executable::parse(library).unwrap().dynamic.unwrap();
    let expected = provider.lookup(b"dcpu_crc_step").unwrap();
    assert_eq!(expected, 0x42181000);
    let linked = executable::parse(app).unwrap().dynamic.unwrap();
    assert_eq!(linked.needed, Some(b"libcrc.so".as_slice()));
    let mut ram = vec![0u8; executable::SPLIT];
    assert!(linked.relocate(&mut ram, None).is_none());
    linked.relocate(&mut ram, Some(&provider)).unwrap();
    let get = |b: &[u8], at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
    let put = |b: &mut [u8], at: usize, x: u64| b[at..at + 8].copy_from_slice(&x.to_le_bytes());
    let dyn_at = get(app, 184) as usize;
    let tag = |key| {
        (dyn_at..dyn_at + get(app, 208) as usize)
            .step_by(16)
            .find(|&at| get(app, at) == key)
            .unwrap()
    };
    // Put a RELATIVE entry in a copy of the actual ET_DYN. The library
    // has a nonzero load bias, unlike the executable below.
    let mut biased = library.to_vec();
    let data = get(library, 128) as usize;
    let end = get(library, 184) as usize + get(library, 208) as usize;
    let text = get(library, 96);
    assert!(text as usize + 24 <= data && end + 48 <= library.len() - 56);
    for at in [96, 104] {
        put(&mut biased, at, text + 24);
    }
    for at in [152, 160, 208, 216] {
        put(&mut biased, at, get(library, at) + 48);
    }
    for (i, word) in [7, text, 8, 24, 9, 24, 0, 0].into_iter().enumerate() {
        put(&mut biased, end - 16 + i * 8, word);
    }
    for (i, word) in [0x200000, 1027, 0x1000].into_iter().enumerate() {
        put(&mut biased, text as usize + i * 8, word);
    }
    executable::parse(&biased)
        .unwrap()
        .dynamic
        .unwrap()
        .relocate(&mut ram, None)
        .unwrap();
    assert_eq!(get(&ram, 0), 0x42181000);
    let rel = (get(app, tag(23) + 8) - 0x42000000) as usize;
    let slot = (get(app, rel) - 0x42200000) as usize;
    assert_eq!(get(&ram, slot), expected as u64);
    for (at, value) in [
        (rel, 0x42001000),
        (rel, u64::MAX - 7),
        (rel, 0x42200001),
        (rel + 8, 0xffff_ffff_0000_0402),
        (rel + 8, 1024),
        (tag(23) + 8, u64::MAX),
        (tag(2) + 8, 23),
        (tag(20) + 8, 17),
        (tag(1) + 8, 0),
        (tag(3), 1),
        (tag(11) + 8, 16),
        (tag(5) + 8, u64::MAX),
        (184, u64::MAX),
        (208, u64::MAX),
    ] {
        let mut bad = app.to_vec();
        put(&mut bad, at, value);
        assert!(
            executable::parse(&bad).is_none(),
            "accepted invalid field {at:x}"
        );
    }
    let mut wrong = library.to_vec();
    let name = wrong
        .windows(13)
        .position(|s| s == b"dcpu_crc_step")
        .unwrap();
    wrong[name] = b'x';
    let wrong = executable::parse(&wrong).unwrap().dynamic.unwrap();
    assert!(linked.relocate(&mut ram, Some(&wrong)).is_none());
    let mut body = app.to_vec();
    for (from, to) in [(23, 7), (2, 8), (20, 9)] {
        put(&mut body, tag(from), to)
    }
    put(&mut body, tag(20) + 8, 24);
    for kind in [257, 1025, 1027] {
        let relative = kind == 1027;
        put(
            &mut body,
            rel + 8,
            if relative { kind } else { kind | (1 << 32) },
        );
        put(
            &mut body,
            rel + 16,
            if relative { 0x42200100 } else { u64::MAX - 7 },
        );
        let image = executable::parse(&body).unwrap();
        image
            .dynamic
            .unwrap()
            .relocate(&mut ram, Some(&provider))
            .unwrap();
        assert_eq!(
            get(&ram, slot),
            if relative {
                0x42200100
            } else {
                expected as u64 - 8
            }
        );
    }
    println!("Verified ELF64 imports, RELATIVE, GLOB_DAT, ABS64, JUMP_SLOT and malformed tables");
}
