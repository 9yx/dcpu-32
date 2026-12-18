//! Exercise the guest parser on each actual output and damaged copies.
#[path = "apps/executable.rs"]
mod executable;
fn main() {
    for name in ["m4", "gpi-spooler", "sh"] {
        assert!(executable::valid_name(name.as_bytes()));
    }
    for name in ["", "-x", "4", "../m4", "m4.new", "M4", "m4\0", "abcdefghijklmnopq"] {
        assert!(!executable::valid_name(name.as_bytes()));
    }
    assert!(!executable::library_name(b"libm4.so"));
    let dir = std::env::args_os().nth(1).unwrap();
    let mut count = 0;
    for name in std::env::args().skip(2) {
        let mut bytes = std::fs::read(std::path::Path::new(&dir).join(&name)).unwrap();
        let image = executable::parse(&bytes).unwrap();
        if name == "libtls.so" {
            check_runtime(&bytes);
        }
        assert_eq!(image.name, name.as_bytes());
        assert_eq!(image.size, bytes.len());
        if name == "cksum" {
            let library = std::path::Path::new(&dir).join("libcrc.so");
            let leaf = library.with_file_name("libtable.so");
            if library.exists() && leaf.exists() {
                check_link(
                    &bytes,
                    &std::fs::read(library).unwrap(),
                    &std::fs::read(leaf).unwrap(),
                )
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
fn check_link(app: &[u8], library: &[u8], leaf: &[u8]) {
    let provider = executable::parse(library).unwrap().dynamic.unwrap();
    let expected = provider.lookup(b"dcpu_crc_step").unwrap();
    assert_eq!(expected, 0x42181000);
    let linked = executable::parse(app).unwrap().dynamic.unwrap();
    assert_eq!(linked.needed().next(), Some(b"libcrc.so".as_slice()));
    let mut ram = vec![0u8; executable::SPLIT];
    assert!(linked.relocate(&mut ram, |_| None).is_none());
    linked
        .relocate(&mut ram, |name| provider.lookup(name))
        .unwrap();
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
    let crc = library;
    let library = leaf;
    let mut biased = leaf.to_vec();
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
        .relocate(&mut ram, |_| None)
        .unwrap();
    assert_eq!(get(&ram, 0), 0x42181000);
    let rel = (get(app, tag(23) + 8) - 0x42000000) as usize;
    let slot = (get(app, rel) - 0x42200000) as usize;
    assert_eq!(get(&ram, slot), expected as u64);
    // Use the real loader with an in-memory file port. Fabricate a second
    // dependency sharing the same leaf to distinguish BFS from DFS.
    let mut alt = crc.to_vec();
    for at in crc
        .windows(9)
        .enumerate()
        .filter_map(|(i, w)| (w == b"libcrc.so").then_some(i))
    {
        alt[at..at + 9].copy_from_slice(b"libalt.so");
    }
    let mut both = app.to_vec();
    // The final RX page can have less than one string table of padding.
    // Use the reserved gap between the program headers and the entry point.
    let start = 64 + usize::from(app[56]) * 56;
    let strings = (get(app, tag(5) + 8) - 0x42000000) as usize;
    let len = get(app, tag(10) + 8) as usize;
    assert!(start + len + 10 <= 4096);
    assert!(both[start..start + len + 10].iter().all(|&b| b == 0));
    both.copy_within(strings..strings + len, start);
    both[start + len..start + len + 10].copy_from_slice(b"libalt.so\0");
    put(&mut both, tag(5) + 8, (start + 0x42000000) as u64);
    put(&mut both, tag(10) + 8, (len + 10) as u64);
    put(&mut both, tag(21), 1);
    put(&mut both, tag(21) + 8, len as u64);
    let mut cycle = leaf.to_vec();
    for at in [152, 160, 208, 216] {
        put(&mut cycle, at, get(leaf, at) + 16);
    }
    put(&mut cycle, end - 16, 1);
    put(&mut cycle, end - 8, get(leaf, get(leaf, 184) as usize + 8));
    cycle[end..end + 16].fill(0);
    let exercise = |exe: &[u8], table: &[u8], capacity: usize| {
        let mut order = Vec::new();
        let mut staging = vec![0xff; capacity];
        let mut data = vec![0; executable::LIMIT];
        let root = executable::parse(exe).unwrap();
        let (app_data, lib_data) = data.split_at_mut(executable::SPLIT);
        let mut cache = vec![0; capacity];
        let mut tls = vec![0; executable::TLS_BYTES];
        let win = executable::Windows {
            code: &mut staging,
            data: lib_data,
            tls: &mut tls[4096..],
        };
        let result = executable::Registry::default().open(
            &mut cache,
            win,
            Some((&root, app_data)),
            &[],
            0,
            |name, out| {
                let file = match name {
                    b"libcrc.so" => crc,
                    b"libtable.so" => table,
                    b"libalt.so" => &alt,
                    _ => return None,
                };
                order.push(name.to_vec());
                let m = executable::parse(file)?;
                out.get_mut(..file.len())?.copy_from_slice(file);
                Some((file.len(), m.memory))
            },
        );
        result.map(|_| {
            assert_eq!(get(&data, slot), expected as u64);
            assert_eq!(staging.last(), Some(&0));
            order
        })
    };
    let capacity = executable::LIMIT - executable::SPLIT;
    assert!(exercise(app, &[], capacity).is_none());
    assert!(exercise(app, leaf, crc.len()).is_none());
    assert_eq!(
        exercise(app, leaf, capacity).unwrap(),
        [b"libcrc.so".as_slice(), b"libtable.so"]
    );
    assert_eq!(
        exercise(&both, &cycle, capacity).unwrap(),
        [b"libcrc.so".as_slice(), b"libalt.so", b"libtable.so"]
    );
    println!(
        "Verified breadth-first resolution, shared leaf, cycle, missing dependency and capacity"
    );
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
    let mut wrong = crc.to_vec();
    let name = wrong
        .windows(13)
        .position(|s| s == b"dcpu_crc_step")
        .unwrap();
    wrong[name] = b'x';
    let wrong = executable::parse(&wrong).unwrap().dynamic.unwrap();
    assert!(linked
        .relocate(&mut ram, |name| wrong.lookup(name))
        .is_none());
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
            .relocate(&mut ram, |name| provider.lookup(name))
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

fn check_runtime(tls: &[u8]) {
    use executable::{Registry, Windows, CAP, TLS_BYTES};
    let mut registry = Registry::default();
    let mut cache = vec![0; CAP];
    let mut data = vec![0; CAP];
    let mut code = vec![0xaa; CAP];
    let mut thread = vec![0xff; TLS_BYTES];
    let open = |r: &mut Registry,
                cache: &mut [u8],
                data: &mut [u8],
                code: &mut [u8],
                thread: &mut [u8],
                mode| {
        let win = Windows {
            code: &mut code[r.used..],
            data: &mut data[r.used..],
            tls: &mut thread[r.tls_used()..],
        };
        r.open(cache, win, None, b"libtls.so", mode, |_, out| {
            out[..tls.len()].copy_from_slice(tls);
            Some((tls.len(), executable::parse(tls)?.memory))
        })
    };
    for bad in [0, 3, 14, 16] {
        assert!(open(
            &mut registry,
            &mut cache,
            &mut data,
            &mut code,
            &mut thread,
            bad
        )
        .is_none());
    }
    let h = open(
        &mut registry,
        &mut cache,
        &mut data,
        &mut code,
        &mut thread,
        2,
    )
    .unwrap();
    let word = |b: &[u8], i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
    assert_eq!(word(&thread, 4096), 41);
    assert_eq!(word(&thread, 4104), 0);
    assert_eq!(
        registry.symbol(&cache, h, b"dcpu_counter", 0x10000),
        Some(0x11000)
    );
    let dyn_offset = word(tls, 184) as usize;
    let rela = (dyn_offset..)
        .step_by(16)
        .find(|&at| word(tls, at) == 7)
        .unwrap();
    let entry = word(tls, rela + 8) as usize;
    assert_eq!(word(&data, word(tls, entry) as usize - 0x200000), 4096);
    thread[4096] = 43;
    assert_eq!(
        open(
            &mut registry,
            &mut cache,
            &mut data,
            &mut code,
            &mut thread,
            10
        ),
        Some(h)
    );
    registry.close(h).unwrap();
    assert!(registry.symbol(&cache, h, b"dcpu_increment", 0).is_some());
    registry.close(h).unwrap();
    assert!(registry.close(h).is_none());
    let h2 = open(
        &mut registry,
        &mut cache,
        &mut data,
        &mut code,
        &mut thread,
        2,
    )
    .unwrap();
    assert_ne!(h2, h);
    assert!(registry.symbol(&cache, h, b"dcpu_increment", 0).is_none());
    assert_eq!(thread[4096], 43);
    for (at, value) in [
        (240, u64::MAX),
        (264, 9),
        (272, 4097),
        (280, 3),
        (entry + 16, 8),
        (entry + 8, 1028),
    ] {
        let mut bad = tls.to_vec();
        bad[at..at + 8].copy_from_slice(&value.to_le_bytes());
        assert!(executable::parse(&bad).is_none(), "TLS at {at}");
    }
    println!("Verified initial-exec TLS, handle lifetime, mode checks and malformed TLS records");
}
