//! Rebuild a compiled locale category for a different text encoding.

use alloc::vec::Vec;
use core::{ffi::CStr, mem::MaybeUninit};
use dcpu32_user::{
    E2BIG,
    encoding::conversion::{Converter, LocaleCodeset},
    locale_data::{CTYPE_CATEGORY, MESSAGE_CATEGORY, MONETARY_CATEGORY,
        Messages, Monetary, NUMERIC_CATEGORY, Numeric, TIME_CATEGORY, classes::{ctype_payload, reencode_ctype_record}, collation::{COLLATE_CATEGORY, reencode_record}, read_time_record, write_time_record},
};

use super::{compile, failure::Failure, source::Definition};

const INVALID: &[u8] = b"invalid or incompatible copied locale record";

pub(super) fn copy<'a>(
    category: &[u8], bytes: &'a [u8], source_codeset: Option<LocaleCodeset>, codeset: LocaleCodeset,
    widths: &[u8], output: &'a mut [u8],
) -> Result<&'a [u8], Failure> {
    let source_codeset = source_codeset.filter(|source| source.name() != codeset.name());
    if category == CTYPE_CATEGORY {
        let (payload, _) = ctype_payload(bytes).ok_or(INVALID)?;
        return if source_codeset.is_some() || !widths.is_empty() {
            reencode_ctype_record(payload, codeset, widths, output).ok_or(Failure::Invalid(INVALID))
        } else {
            Ok(payload)
        };
    }
    let Some(source_codeset) = source_codeset else {
        return Ok(bytes);
    };
    if category == COLLATE_CATEGORY {
        return reencode_record(bytes, codeset, output).ok_or(Failure::Invalid(INVALID));
    }
    let decoder = Converter::new(b"UTF-8", source_codeset.name()).ok_or(INVALID)?;
    let definition = match category {
        MESSAGE_CATEGORY => {
            let messages = Messages::from_record(bytes).ok_or(INVALID)?;
            Definition::Messages(decode(decoder, messages.yes)?, decode(decoder, messages.no)?)
        }
        NUMERIC_CATEGORY => {
            let numeric = Numeric::from_record(bytes).ok_or(INVALID)?;
            let thousands = decode(decoder, numeric.thousands)?;
            if core::str::from_utf8(&thousands).map_err(|_| INVALID)?.chars().next() != numeric.separator {
                return Err(Failure::Invalid(INVALID));
            }
            Definition::Numeric(decode(decoder, numeric.radix)?, thousands, numeric.grouping.to_bytes_with_nul().to_vec())
        }
        MONETARY_CATEGORY => {
            let money = Monetary::from_record(bytes).ok_or(INVALID)?;
            Definition::Monetary([
                decode(decoder, money.international)?,
                decode(decoder, money.currency)?,
                decode(decoder, money.radix)?,
                decode(decoder, money.thousands)?,
                money.grouping.to_bytes_with_nul().to_vec(),
                decode(decoder, money.positive)?,
                decode(decoder, money.negative)?,
            ], money.settings)
        }
        TIME_CATEGORY => {
            // Calendar record fields are stored in UTF-8 regardless of their output codeset.
            let calendar = read_time_record(bytes).ok_or(INVALID)?;
            return write_time_record(&calendar.fields, codeset, output)
                .ok_or(Failure::Invalid(b"copied calendar is not representable in the selected charmap"));
        }
        _ => return Err(Failure::Invalid(INVALID)),
    };
    compile(definition, codeset, widths, output).map(|(_, record)| record)
}

fn decode(converter: Converter, text: &CStr) -> Result<Vec<u8>, &'static [u8]> {
    let mut buffer = [MaybeUninit::uninit(); 256];
    let mut decoded = Vec::new();
    let mut input = text.to_bytes();
    while !input.is_empty() {
        let result = converter.convert(input, &mut buffer);
        if result.nonidentical != 0 || !matches!(result.error, None | Some(E2BIG)) {
            return Err(INVALID);
        }
        decoded.try_reserve(result.output.len()).map_err(|_| INVALID)?;
        decoded.extend_from_slice(result.output);
        input = &input[result.consumed..];
    }
    Ok(decoded)
}
