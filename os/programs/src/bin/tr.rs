#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/collation.rs"]
mod collation;
#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;

use dcpu32_programs::{
    io::diagnostic,
    startup::Startup,
    tr::{CharacterFilter, CharacterOrder, Options, Translator},
};
use dcpu32_user::{
    EINTR, ffi::{__dcpu_mb_cur_max, btowc, locale_byte_class, locale_pattern_class, select_environment_ctype,
                 tolower, towlower, toupper, towupper, CollationProfile, WEOF}, read,
};
use lines::BufferedOutput;

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let _ = unsafe { select_environment_ctype() };
    let mut args = start.operands().peekable();
    let mut options = Options::default();
    let mut character_complement = false;
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            break;
        }
        for &flag in &option[1..] {
            match flag {
                b'c' | b'C' => {
                    options.complement = true;
                    character_complement = flag == b'C';
                }
                b'd' => options.delete = true,
                b's' => options.squeeze = true,
                _ => return usage(),
            }
        }
    }

    let (Some(first), second, None) = (args.next(), args.next(), args.next()) else {
        return usage();
    };
    let second = if options.complement && options.delete && !options.squeeze { None } else { second };
    if __dcpu_mb_cur_max() > 1 && (!options.complement || character_complement) {
        let profile = collation::profile_from_environment(start);
        let order_profile = if options.complement && !options.delete && second.is_some() {
            profile
        } else {
            &CollationProfile::Byte
        };
        let unicode = match order_profile {
            CollationProfile::Unicode(order, _) => Some(collation::unicode_collator(*order)),
            _ => None,
        };
        let compare = |left: char, right: char| {
            unicode.as_ref().unwrap().compare(left.encode_utf8(&mut [0; 4]).as_bytes(),
                                              right.encode_utf8(&mut [0; 4]).as_bytes())
        };
        let order = match order_profile {
            CollationProfile::Byte => CharacterOrder::Scalar,
            CollationProfile::Installed(record) => CharacterOrder::Installed(*record),
            CollationProfile::Unicode(..) => CharacterOrder::Locale(&compare),
        };
        let case_map = |ch, upper| char::from_u32(if upper { towupper(ch as u32) } else { towlower(ch as u32) }).unwrap_or(ch);
        let Ok(mut filter) = CharacterFilter::new(options, first, second, locale_pattern_class,
                                                  profile.pattern_record(), order, case_map) else {
            return usage();
        };
        return stream(|bytes, end, output| filter.apply(bytes, end, |part| output.append(part)));
    }
    let mut alphabet = [0; 256];
    let complement_order = if character_complement && __dcpu_mb_cur_max() == 1 {
        let mut length = 0;
        for byte in 0..=u8::MAX {
            if btowc(i32::from(byte)) != WEOF {
                alphabet[length] = byte;
                length += 1;
            }
        }
        let alphabet = &mut alphabet[..length];
        if !options.delete && second.is_some() {
            let compare = collation::from_environment(start);
            alphabet.sort_unstable_by(|&left, &right| compare(&[left], &[right]).then(left.cmp(&right)));
        }
        Some(&*alphabet)
    } else {
        None
    };
    let case_map = |byte: u8, upper| {
        let value = i32::from(byte);
        (if upper { toupper(value) } else { tolower(value) }) as u8
    };
    let classes = if __dcpu_mb_cur_max() == 1 { locale_pattern_class } else { locale_byte_class };
    let Ok(mut translator) = Translator::new_with_locale(options, first, second, classes, case_map, complement_order) else {
        return usage();
    };
    stream(|bytes, _, output| {
        let used = translator.apply(bytes);
        output.append(&bytes[..used])?;
        Ok(bytes.len())
    })
}

fn stream(mut apply: impl FnMut(&mut [u8], bool, &mut BufferedOutput) -> Result<usize, u32>) -> i32 {
    const BLOCK: usize = 4096;
    let mut block = [0; BLOCK + 3];
    let mut pending = 0;
    let mut output = BufferedOutput::new(1);
    loop {
        let length = match read(0, &mut block[pending..pending + BLOCK]) {
            Ok(length) => length,
            Err(EINTR) => continue,
            Err(_) => {
                diagnostic(b"tr", b"", b"cannot read input");
                return 1;
            }
        };
        let end = pending + length;
        let Ok(consumed) = apply(&mut block[..end], length == 0, &mut output)
            .and_then(|consumed| output.flush().map(|()| consumed))
        else {
            diagnostic(b"tr", b"", b"cannot write output");
            return 1;
        };
        if length == 0 {
            return 0;
        }
        pending = end - consumed;
        block.copy_within(consumed..end, 0);
    }
}

fn usage() -> i32 {
    diagnostic(b"tr", b"", b"invalid character set or usage: tr [-cCds] string1 [string2]");
    1
}
