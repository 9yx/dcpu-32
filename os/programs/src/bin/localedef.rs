#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/atomic_file.rs"]
mod atomic_file;
#[path = "localedef/charmap.rs"]
mod charmap_file;
#[path = "localedef/collate_source.rs"]
mod collate_source;
#[path = "localedef/compiled.rs"]
mod compiled;
#[path = "localedef/copy_source.rs"]
mod copy_source;
#[path = "localedef/ctype_source.rs"]
mod ctype_source;
#[path = "localedef/source.rs"]
mod source;

use alloc::vec::Vec;
use core::{ffi::CStr, mem::MaybeUninit};
use dcpu32_programs::{io::{diagnostic, input, write_all}, startup::Startup};
use dcpu32_user::{
    EEXIST, EINTR, ENOMEM, ENOTDIR, PATH_MAX,
    encoding::conversion::{Converter, LocaleCodeset},
    locale_data::{
        CTYPE_CATEGORY, DIRECTORY, MESSAGE_CATEGORY, MONETARY_CATEGORY, MONETARY_STRINGS, NUMERIC_CATEGORY, RECORD_MAX,
        TIME_CATEGORY, TIME_KEYWORDS, Messages, Monetary, Numeric, posix_time_fields, valid_name, write_time_record,
        write_width_record, classes::write_class_record, collation::{COLLATE_CATEGORY, write_record as write_collation},
    },
    mkdir, read, stat, stat::{S_IFDIR, S_IFMT},
    regex::{Regex, Syntax},
};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"localedef";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut input_path = None;
    let mut charmap = None;
    let mut target_codeset = None;
    let mut allow_warnings = false;
    while let Some(option) = args.next_if(|argument| argument.starts_with(b"-") && *argument != b"-") {
        if option == b"--" {
            break;
        }
        if option == b"-c" {
            allow_warnings = true;
            continue;
        }
        let (&kind, attached) = match option[1..].split_first() {
            Some(parts) => parts,
            None => return usage(),
        };
        let value = if attached.is_empty() { args.next() } else { Some(attached) };
        let slot = match kind {
            b'i' => &mut input_path,
            b'f' => &mut charmap,
            b'u' => &mut target_codeset,
            _ => return usage(),
        };
        if value.is_none() || slot.is_some() {
            return usage();
        }
        *slot = value;
    }
    let Some(destination) = args.next() else { return usage() };
    if args.next().is_some() || destination.is_empty() {
        return usage();
    }

    let requested = match target_codeset {
        Some(name) => match LocaleCodeset::named(name) {
            Some(codeset) => Some(codeset),
            None => {
                diagnostic(NAME, name, b"unsupported target codeset");
                return 2;
            }
        },
        None => None,
    };
    let charmap = charmap.unwrap_or_else(|| requested.unwrap_or(LocaleCodeset::UTF8).name());
    let charmap_file;
    let (codeset, symbols, widths) = if let Some(codeset) = LocaleCodeset::named(charmap) {
        if requested.is_some_and(|target| target.name() != codeset.name()) {
            diagnostic(NAME, charmap, b"charmap codeset conflicts with -u");
            return 2;
        }
        (codeset, None, None)
    } else {
        let charmap_data = match input(charmap, read_source) {
            Ok(data) => data,
            Err(_) => {
                diagnostic(NAME, charmap, b"cannot read charmap");
                return 2;
            }
        };
        charmap_file = match charmap_file::parse(&charmap_data, requested) {
            Ok(file) => file,
            Err(message) => {
                diagnostic(NAME, charmap, message);
                return 2;
            }
        };
        (charmap_file.codeset, Some(&charmap_file.symbols), charmap_file.widths.as_ref())
    };
    let input_path = input_path.unwrap_or(b"-");
    let Ok(data) = input(input_path, read_source) else {
        diagnostic(NAME, input_path, b"cannot read locale source");
        return 2;
    };
    let mut warned = false;
    let mut warn = |message| {
        diagnostic(NAME, input_path, message);
        warned = true;
    };
    let records = match source::parse(&data, symbols, codeset, None, &mut warn).and_then(|definitions| {
        let mut buffer = [0; RECORD_MAX];
        let mut width_buffer = [0; RECORD_MAX];
        let widths = if let Some(widths) = widths {
            let entries = widths.entries.iter().map(|(&ch, &width)| (ch, width));
            write_width_record(codeset, widths.default, entries, &mut width_buffer)
                .ok_or(b"invalid or oversized character widths".as_slice())?
        } else {
            &[]
        };
        let mut records = Vec::new();
        let source_path = start.environment_value(c"I18NPATH").map(CStr::to_bytes).unwrap_or_default();
        let installed_path = start.environment_value(c"LOCPATH").map(CStr::to_bytes).unwrap_or_default();
        for (category, definition) in definitions {
            let definition = copy_source::resolve(category, definition, symbols, codeset, source_path, installed_path, &mut warn)?;
            let bytes = match definition {
                source::Definition::Compiled(record) => compiled::copy(category, record, codeset, widths, &mut buffer)?,
                definition => compile(definition, codeset, widths, &mut buffer)?.1,
            };
            records.push((category, bytes.to_vec()));
        }
        if !widths.is_empty() && !records.iter().any(|(category, _)| *category == CTYPE_CATEGORY) {
            records.push((CTYPE_CATEGORY, widths.to_vec()));
        }
        Ok(records)
    }) {
        Ok(records) => records,
        Err(message) => {
            diagnostic(NAME, input_path, message);
            return 2;
        }
    };
    if warned && !allow_warnings {
        return 4;
    }
    let mut report = Vec::new();
    let installation = records.into_iter().try_for_each(|(category, record)| {
        install(destination, category, &record)?;
        report.extend_from_slice(category);
        report.push(b'\n');
        Ok::<(), u32>(())
    });
    let printed = write_all(1, &report);
    if installation.is_err() {
        diagnostic(NAME, destination, b"cannot install locale category");
        return 2;
    }
    if printed.is_err() {
        diagnostic(NAME, b"", b"cannot write locale category report");
        return 4;
    }
    i32::from(warned)
}

fn compile<'a>(
    definition: source::Definition, codeset: LocaleCodeset, widths: &[u8], output: &'a mut [u8],
) -> Result<(&'static [u8], &'a [u8]), &'static [u8]> {
    let converter = Converter::new(codeset.name(), b"UTF-8").unwrap();
    match definition {
        source::Definition::Copy(_) | source::Definition::Compiled(_) => unreachable!("copy resolved before compilation"),
        source::Definition::Ctype(data) => {
            let named = data.named.iter().map(|(name, members)| (name.as_slice(), members.iter().copied()));
            let record = write_class_record(codeset, widths, data.entries.into_iter(),
                data.mappings.map(|pairs| pairs.into_iter()), named, output)
                .ok_or(b"invalid or oversized character classifications".as_slice())?;
            Ok((CTYPE_CATEGORY, record))
        }
        source::Definition::Collate(data) => {
            let record = write_collation(codeset, &data.flags, &data.undefined[..data.flags.len()],
                data.rows.into_iter(), data.contractions.iter().map(|(text, &weights)| (text.as_str(), weights)),
                &data.expansions, &data.ranges, output).ok_or(b"invalid or oversized collation rules".as_slice())?;
            Ok((COLLATE_CATEGORY, record))
        }
        source::Definition::Messages(yes, no) => {
            let mut yes_bytes = [MaybeUninit::uninit(); RECORD_MAX];
            let mut no_bytes = [MaybeUninit::uninit(); RECORD_MAX];
            let invalid = b"invalid or unrepresentable response expression".as_slice();
            let yes = pattern(&yes, converter, &mut yes_bytes).ok_or(invalid)?;
            let no = pattern(&no, converter, &mut no_bytes).ok_or(invalid)?;
            let record = (Messages { yes, no }).write_encoded_record(codeset, output)
                .ok_or(b"message category exceeds the record size".as_slice())?;
            Ok((MESSAGE_CATEGORY, record))
        }
        source::Definition::Numeric(radix, thousands, grouping) => {
            let invalid = b"invalid or unrepresentable numeric conventions".as_slice();
            let mut scalars = core::str::from_utf8(&thousands).map_err(|_| invalid)?.chars();
            let separator = scalars.next();
            if scalars.next().is_some() {
                return Err(invalid);
            }
            let mut radix_bytes = [MaybeUninit::uninit(); 5];
            let mut thousands_bytes = [MaybeUninit::uninit(); 5];
            let radix = encoded_string(&radix, converter, &mut radix_bytes).ok_or(invalid)?;
            let thousands = encoded_string(&thousands, converter, &mut thousands_bytes).ok_or(invalid)?;
            let grouping = CStr::from_bytes_with_nul(&grouping).map_err(|_| invalid)?;
            let record = (Numeric { radix, thousands, grouping, separator }).write_encoded_record(codeset, output).ok_or(invalid)?;
            Ok((NUMERIC_CATEGORY, record))
        }
        source::Definition::Monetary(strings, settings) => {
            let invalid = b"invalid or unrepresentable monetary conventions".as_slice();
            if !strings[0].is_empty() && core::str::from_utf8(&strings[0]).map_err(|_| invalid)?.chars().count() != 4 {
                return Err(invalid);
            }
            let mut fields = [c""; MONETARY_STRINGS.len()];
            let mut storage: [Vec<u8>; MONETARY_STRINGS.len()] = Default::default();
            let mut buffer = [MaybeUninit::uninit(); RECORD_MAX];
            for (index, ((field, bytes), source)) in fields.iter_mut().zip(&mut storage).zip(&strings).enumerate() {
                *field = if MONETARY_STRINGS[index] == b"mon_grouping" {
                    CStr::from_bytes_with_nul(source).map_err(|_| invalid)?
                } else {
                    let encoded = encoded_string(source, converter, &mut buffer).ok_or(invalid)?.to_bytes_with_nul();
                    bytes.try_reserve_exact(encoded.len()).map_err(|_| invalid)?;
                    bytes.extend_from_slice(encoded);
                    CStr::from_bytes_with_nul(bytes).map_err(|_| invalid)?
                };
            }
            let record = Monetary::from_fields(fields, settings).write_encoded_record(codeset, output).ok_or(invalid)?;
            Ok((MONETARY_CATEGORY, record))
        }
        source::Definition::Time { fields: mut values, mut alternate_digits, mut era } => {
            let invalid = b"invalid, recursive or unrepresentable calendar definition".as_slice();
            for value in values.iter_mut().flatten().flatten().chain(&mut alternate_digits).chain(era.iter_mut().flatten()) {
                value.push(0);
            }
            let mut fields = posix_time_fields();
            let mut offset = 0;
            for (list, (_, length)) in values.iter().zip(TIME_KEYWORDS) {
                if let Some(list) = list {
                    for (field, value) in fields[offset..offset + length].iter_mut().zip(list) {
                        *field = CStr::from_bytes_with_nul(value).map_err(|_| invalid)?;
                    }
                }
                offset += length;
            }
            if values[9].is_none() {
                fields.copy_within(20..32, 44);
            }
            if values[10].is_none() {
                fields.copy_within(32..44, 56);
            }
            if let Some(digits) = &alternate_digits {
                fields[68] = CStr::from_bytes_with_nul(digits).map_err(|_| invalid)?;
            }
            for (field, value) in fields[69..].iter_mut().zip(&era) {
                if let Some(value) = value {
                    *field = CStr::from_bytes_with_nul(value).map_err(|_| invalid)?;
                }
            }
            Ok((TIME_CATEGORY, write_time_record(&fields, codeset, output).ok_or(invalid)?))
        }
    }
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: localedef [-c] [-f charmap] [-i source] [-u codeset] name");
    2
}

fn read_source(fd: i32) -> Result<Vec<u8>, u32> {
    let mut source = Vec::new();
    let mut buffer = [0; 1024];
    loop {
        match read(fd, &mut buffer) {
            Ok(0) => return Ok(source),
            Ok(count) => {
                if source.len() + count > 32768 {
                    return Err(dcpu32_user::EFBIG);
                }
                source.try_reserve(count).map_err(|_| ENOMEM)?;
                source.extend_from_slice(&buffer[..count]);
            }
            Err(EINTR) => (),
            Err(error) => return Err(error),
        }
    }
}

fn pattern<'a>(utf8: &[u8], converter: Converter, output: &'a mut [MaybeUninit<u8>]) -> Option<&'a CStr> {
    Regex::compile(utf8, Syntax::Extended { minimal: false }).ok()?;
    encoded_string(utf8, converter, output)
}

fn encoded_string<'a>(utf8: &[u8], converter: Converter, output: &'a mut [MaybeUninit<u8>]) -> Option<&'a CStr> {
    let used = {
        let limit = output.len().checked_sub(1)?;
        let result = converter.convert(utf8, &mut output[..limit]);
        if result.error.is_some() || result.nonidentical != 0 {
            return None;
        }
        result.output.len()
    };
    output[used].write(0);
    // The converter initialized the prefix and we added the terminator.
    let bytes = unsafe { core::slice::from_raw_parts(output.as_ptr().cast(), used + 1) };
    CStr::from_bytes_with_nul(bytes).ok()
}

fn install(destination: &[u8], category: &[u8], record: &[u8]) -> Result<(), u32> {
    let mut path = Vec::new();
    if !destination.contains(&b'/') {
        if !valid_name(destination) || matches!(destination, b"C" | b"POSIX") {
            return Err(dcpu32_user::EINVAL);
        }
        path.extend_from_slice(DIRECTORY);
        path.push(b'/');
    }
    if path.len() + destination.len() + category.len() + 1 >= PATH_MAX {
        return Err(dcpu32_user::ENAMETOOLONG);
    }
    path.extend_from_slice(destination);
    match mkdir(&path, 0o777) {
        Ok(()) => (),
        Err(EEXIST) if stat(&path)?.st_mode & S_IFMT == S_IFDIR => (),
        Err(EEXIST) => return Err(ENOTDIR),
        Err(error) => return Err(error),
    }
    if !path.ends_with(b"/") {
        path.push(b'/');
    }
    path.extend_from_slice(category);
    let mode = stat(&path).ok().map(|file| file.st_mode & 0o777);
    atomic_file::publish(&path, mode, record, b".localedef.XXXXXX")
}
