#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/atomic_file.rs"]
mod atomic_file;
#[path = "common/c_escape.rs"]
mod c_escape;
#[path = "common/charmap.rs"]
mod charmap_syntax;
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
#[path = "localedef/failure.rs"]
mod failure;
#[path = "localedef/installation.rs"]
mod installation;
#[path = "localedef/source.rs"]
mod source;
#[path = "localedef/source_file.rs"]
mod source_file;

use alloc::vec::Vec;
use core::{ffi::CStr, mem::MaybeUninit};
use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use failure::Failure;
use dcpu32_user::{
    EINTR, ENOENT, ENOMEM,
    encoding::conversion::{Converter, LocaleCodeset},
    locale_data::{
        CTYPE_CATEGORY, MESSAGE_CATEGORY, MONETARY_CATEGORY, MONETARY_STRINGS, NUMERIC_CATEGORY, RECORD_MAX,
        TIME_CATEGORY, TIME_KEYWORDS, Messages, Monetary, Numeric, posix_time_fields, write_time_record,
        write_width_record, classes::{write_builtin_ctype_record, write_class_record, write_ctype_charmap},
        collation::{COLLATE_CATEGORY, write_record as write_collation},
    },
    options::{self, Cursor, Outcome},
    read,
    regex::{Regex, Syntax},
};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"localedef";

fn run(start: &Startup<'_>) -> i32 {
    let args: Vec<_> = start.operands().collect();
    let argument = |index: usize| args.get(index - 1).copied();
    let mut index = 1;
    let mut cursor = Cursor::Next;
    let mut input_path = None;
    let mut charmap = None;
    let mut target_codeset = None;
    let mut allow_warnings = false;
    loop {
        let step = options::scan(b"ci:f:u:", index, cursor, argument);
        index = step.index;
        cursor = step.cursor;
        match step.outcome {
            Outcome::Found(b'c', None) => allow_warnings = true,
            Outcome::Found(b'i', value @ Some(_)) if input_path.is_none() => input_path = value,
            Outcome::Found(b'f', value @ Some(_)) if charmap.is_none() => charmap = value,
            Outcome::Found(b'u', value @ Some(_)) if target_codeset.is_none() => target_codeset = value,
            Outcome::End => break,
            _ => return usage(),
        }
    }
    let Some(destination) = argument(index) else { return usage() };
    if argument(index + 1).is_some() || destination.is_empty() {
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
    let source_path = start.environment_value(c"I18NPATH").map(CStr::to_bytes).unwrap_or_default();
    let (builtin, file) = match charmap {
        Some(path) => {
            let builtin = LocaleCodeset::named(path);
            match source_file::read(path, source_path, source_file::Kind::Charmap) {
                Ok(data) => match charmap_file::parse(&data, requested) {
                    Ok(file) => (None, Some(file)),
                    Err(failure) => {
                        diagnostic(NAME, path, failure.message());
                        return failure.status();
                    }
                },
                Err(ENOENT) if builtin.is_some() => {
                    if requested.is_some_and(|target| Some(target.name()) != builtin.map(LocaleCodeset::name)) {
                        diagnostic(NAME, path, b"charmap codeset conflicts with -u");
                        return 4;
                    }
                    (builtin, None)
                }
                Err(error) => {
                    diagnostic(NAME, path, b"cannot read charmap");
                    return Failure::from_io(error, b"cannot read charmap").status();
                }
            }
        }
        None => (requested, None),
    };
    let (codeset, symbols, widths) = match &file {
        Some(file) => (file.codeset, Some(&file.symbols), file.widths.as_ref()),
        None => (builtin.unwrap_or(LocaleCodeset::UTF8), None, None),
    };
    let input_path = input_path.unwrap_or(b"-");
    let data = match source_file::read(input_path, source_path, source_file::Kind::Locale) {
        Ok(data) => data,
        Err(error) => {
            diagnostic(NAME, input_path, b"cannot read locale source");
            return Failure::from_io(error, b"cannot read locale source").status();
        }
    };
    let mut warned = false;
    let mut warn = |message| {
        diagnostic(NAME, input_path, message);
        warned = true;
    };
    let definitions = source::parse(&data, symbols, codeset, None, &mut warn);
    drop(data);
    let (mut records, initial_ctype) = match definitions.and_then(|definitions| {
        let mut buffer = [0; RECORD_MAX];
        let mut width_buffer = [0; RECORD_MAX];
        let widths = if let Some(widths) = widths {
            let entries = widths.entries.iter().map(|(&ch, &width)| (ch, width));
            write_width_record(codeset, widths.default, entries, &mut width_buffer)
                .ok_or(Failure::Limit(b"invalid or oversized character widths"))?
        } else {
            &[]
        };
        let mut records = Vec::new();
        let installed_path = start.environment_value(c"LOCPATH").map(CStr::to_bytes).unwrap_or_default();
        for (category, definition) in definitions {
            let definition = copy_source::resolve(category, definition, symbols, codeset, source_path, installed_path, &mut warn)?;
            let bytes = match definition {
                source::Definition::Compiled { bytes, codeset: source_codeset } => {
                    compiled::copy(category, &bytes, source_codeset, codeset, widths, &mut buffer)?.to_vec()
                }
                definition => compile(definition, codeset, widths, &mut buffer)?.1.to_vec(),
            };
            records.push((category, bytes));
        }
        if !widths.is_empty() && !records.iter().any(|(category, _)| *category == CTYPE_CATEGORY) {
            records.push((CTYPE_CATEGORY, widths.to_vec()));
        }
        let mut initial_ctype = None;
        if let Some(name) = charmap {
            let invalid = Failure::Limit(b"character map name exceeds the LC_CTYPE record size");
            if let Some((_, record)) = records.iter_mut().find(|(category, _)| *category == CTYPE_CATEGORY) {
                *record = write_ctype_charmap(record, name, &mut buffer).ok_or(invalid)?.to_vec();
            } else {
                let mut builtin = [0; 64];
                let record = write_builtin_ctype_record(codeset, &mut builtin).ok_or(b"cannot encode built-in LC_CTYPE".as_slice())?;
                initial_ctype = Some(write_ctype_charmap(record, name, &mut buffer).ok_or(invalid)?.to_vec());
            }
        }
        Ok((records, initial_ctype))
    }) {
        Ok(records) => records,
        Err(failure) => {
            diagnostic(NAME, input_path, failure.message());
            return failure.status();
        }
    };
    if warned && !allow_warnings {
        return 4;
    }
    let mut installed = 0;
    let installation = installation::install(destination, &mut records, initial_ctype, &mut installed);
    let mut report = Vec::new();
    for (category, _) in &records[..installed] {
        report.extend_from_slice(category);
        report.push(b'\n');
    }
    let printed = write_all(1, &report);
    if let Err(error) = installation {
        diagnostic(NAME, destination, b"cannot install locale category");
        return Failure::from_io(error, b"cannot install locale category").status();
    }
    if printed.is_err() {
        diagnostic(NAME, b"", b"cannot write locale category report");
        return 4;
    }
    i32::from(warned)
}

fn compile<'a>(
    definition: source::Definition, codeset: LocaleCodeset, widths: &[u8], output: &'a mut [u8],
) -> Result<(&'static [u8], &'a [u8]), Failure> {
    let converter = Converter::new(codeset.name(), b"UTF-8").unwrap();
    match definition {
        source::Definition::Copy(_) | source::Definition::Compiled { .. } => {
            unreachable!("copy resolved before compilation")
        }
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
            let yes = pattern(&yes, converter, &mut yes_bytes, invalid)?;
            let no = pattern(&no, converter, &mut no_bytes, invalid)?;
            let record = (Messages { yes, no }).write_encoded_record(codeset, output)
                .ok_or(Failure::Limit(b"message category exceeds the record size"))?;
            Ok((MESSAGE_CATEGORY, record))
        }
        source::Definition::Numeric(radix, thousands, grouping) => {
            let invalid = b"invalid or unrepresentable numeric conventions".as_slice();
            let mut scalars = core::str::from_utf8(&thousands).map_err(|_| invalid)?.chars();
            let separator = scalars.next();
            if scalars.next().is_some() {
                return Err(invalid.into());
            }
            let mut radix_bytes = [MaybeUninit::uninit(); 5];
            let mut thousands_bytes = [MaybeUninit::uninit(); 5];
            let radix = encoded_string(&radix, converter, &mut radix_bytes, invalid)?;
            let thousands = encoded_string(&thousands, converter, &mut thousands_bytes, invalid)?;
            let grouping = CStr::from_bytes_with_nul(&grouping).map_err(|_| invalid)?;
            let record = (Numeric { radix, thousands, grouping, separator }).write_encoded_record(codeset, output).ok_or(invalid)?;
            Ok((NUMERIC_CATEGORY, record))
        }
        source::Definition::Monetary(strings, settings) => {
            let invalid = b"invalid or unrepresentable monetary conventions".as_slice();
            if !strings[0].is_empty() && core::str::from_utf8(&strings[0]).map_err(|_| invalid)?.chars().count() != 4 {
                return Err(invalid.into());
            }
            let mut fields = [c""; MONETARY_STRINGS.len()];
            let mut storage: [Vec<u8>; MONETARY_STRINGS.len()] = Default::default();
            let mut buffer = [MaybeUninit::uninit(); RECORD_MAX];
            for (index, ((field, bytes), source)) in fields.iter_mut().zip(&mut storage).zip(&strings).enumerate() {
                *field = if MONETARY_STRINGS[index] == b"mon_grouping" {
                    CStr::from_bytes_with_nul(source).map_err(|_| invalid)?
                } else {
                    let encoded = encoded_string(source, converter, &mut buffer, invalid)?.to_bytes_with_nul();
                    bytes.try_reserve_exact(encoded.len()).map_err(|_| Failure::Limit(invalid))?;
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
    4
}

fn read_source(fd: i32) -> Result<Vec<u8>, u32> {
    let mut source = Vec::new();
    let mut buffer = [0; 1024];
    loop {
        match read(fd, &mut buffer) {
            Ok(0) => return Ok(source),
            Ok(count) => {
                source.try_reserve(count).map_err(|_| ENOMEM)?;
                source.extend_from_slice(&buffer[..count]);
            }
            Err(EINTR) => (),
            Err(error) => return Err(error),
        }
    }
}

fn pattern<'a>(
    utf8: &[u8], converter: Converter, output: &'a mut [MaybeUninit<u8>], invalid: &'static [u8],
) -> Result<&'a CStr, Failure> {
    Regex::compile(utf8, Syntax::Extended { minimal: false }).map_err(|_| Failure::Invalid(invalid))?;
    let pattern = encoded_string(utf8, converter, output, invalid)?;
    if pattern.is_empty() {
        return Err(Failure::Invalid(invalid));
    }
    Ok(pattern)
}

fn encoded_string<'a>(
    utf8: &[u8], converter: Converter, output: &'a mut [MaybeUninit<u8>], invalid: &'static [u8],
) -> Result<&'a CStr, Failure> {
    let used = {
        let limit = output.len().checked_sub(1).ok_or(Failure::Limit(invalid))?;
        let result = converter.convert(utf8, &mut output[..limit]);
        if result.error == Some(dcpu32_user::E2BIG) {
            return Err(Failure::Limit(invalid));
        }
        if result.error.is_some() || result.nonidentical != 0 {
            return Err(Failure::Invalid(invalid));
        }
        result.output.len()
    };
    output[used].write(0);
    // The converter initialized the prefix and we added the terminator.
    let bytes = unsafe { core::slice::from_raw_parts(output.as_ptr().cast(), used + 1) };
    CStr::from_bytes_with_nul(bytes).map_err(|_| Failure::Invalid(invalid))
}
