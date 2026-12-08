use core::{ptr, str};
use dcpu32_user::{
    encoding::case::CaseMapping,
    ffi::{locale_regex_case, towlower, towupper, wcrtomb},
};

use super::options::Case;

pub(super) struct Conversion {
    mapping: CaseMapping,
    map: extern "C" fn(u32) -> u32,
    pending: [u8; 4],
    used: usize,
}

impl Conversion {
    pub(super) fn new(case: Case) -> Self {
        Self {
            mapping: locale_regex_case(),
            map: match case { Case::Lower => towlower, Case::Upper => towupper },
            pending: [0; 4],
            used: 0,
        }
    }

    pub(super) fn push<E>(
        &mut self, bytes: &[u8], emit: &mut impl FnMut(&mut [u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        for &byte in bytes {
            self.pending[self.used] = byte;
            self.used += 1;
            while self.used != 0 {
                let pending = &self.pending[..self.used];
                let consumed = if let Some((character, width)) = self.mapping.decode(pending) {
                    let mapped = (self.map)(character as u32);
                    let mut encoded = [0; 4];
                    let length = if mapped == character as u32 {
                        0
                    } else {
                        // The active guest codesets encode at most four bytes per character.
                        unsafe { wcrtomb(encoded.as_mut_ptr().cast(), mapped as i32, ptr::null_mut()) }
                    };
                    if (1..=encoded.len()).contains(&length) {
                        emit(&mut encoded[..length])?;
                    } else {
                        emit(&mut self.pending[..width])?;
                    }
                    width
                } else if self.mapping.is_utf8()
                    && str::from_utf8(pending).is_err_and(|error| error.error_len().is_none())
                {
                    break;
                } else {
                    emit(&mut self.pending[..1])?;
                    1
                };
                self.pending.copy_within(consumed..self.used, 0);
                self.used -= consumed;
            }
        }
        Ok(())
    }

    pub(super) fn finish<E>(
        &mut self, emit: &mut impl FnMut(&mut [u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        for byte in self.pending[..self.used].chunks_mut(1) {
            emit(byte)?;
        }
        self.used = 0;
        Ok(())
    }
}
