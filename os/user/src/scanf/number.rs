//! Consume the longest prefix of a numeric input item using one lookahead byte.

use super::{Input, Scratch};

pub(super) struct Field<'a, F, S> {
    pub input: &'a mut Input<F>,
    pub scratch: &'a mut S,
    pub remaining: usize,
}

impl<F: FnMut() -> Result<Option<u8>, u32>, S: Scratch> Field<'_, F, S> {
    fn take(&mut self, accept: impl FnOnce(u8) -> bool) -> Result<bool, u32> {
        if self.remaining == 0 {
            return Ok(false);
        }
        let Some(byte) = self.input.peek()?.filter(|&byte| accept(byte)) else {
            return Ok(false);
        };
        self.scratch.push(byte)?;
        self.input.consume();
        self.remaining -= 1;
        Ok(true)
    }

    pub(super) fn take_while(&mut self, accept: impl Fn(u8) -> bool) -> Result<bool, u32> {
        let mut matched = false;
        while self.take(&accept)? {
            matched = true;
        }
        Ok(matched)
    }

    pub(super) fn integer(&mut self, mut base: i32) -> Result<(), u32> {
        self.take(|b| matches!(b, b'+' | b'-'))?;
        if matches!(base, 0 | 16) && self.take(|b| b == b'0')? {
            if self.take(|b| matches!(b, b'x' | b'X'))? {
                base = 16;
            } else if base == 0 {
                base = 8;
            }
        }
        if base == 0 {
            base = 10;
        }
        self.take_while(|byte| (byte as char).is_digit(base as u32))?;
        Ok(())
    }

    fn rest(&mut self, suffix: &[u8]) -> Result<bool, u32> {
        for &expected in suffix {
            if !self.take(|byte| byte.eq_ignore_ascii_case(&expected))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn floating(&mut self) -> Result<(), u32> {
        self.take(|b| matches!(b, b'+' | b'-'))?;
        if self.take(|b| b.eq_ignore_ascii_case(&b'i'))? {
            if self.rest(b"nf")? && self.take(|b| b.eq_ignore_ascii_case(&b'i'))? {
                self.rest(b"nity")?;
            }
            return Ok(());
        }
        if self.take(|b| b.eq_ignore_ascii_case(&b'n'))? {
            if self.rest(b"an")? && self.take(|b| b == b'(')? {
                self.take_while(|b| b.is_ascii_alphanumeric() || b == b'_')?;
                self.take(|b| b == b')')?;
            }
            return Ok(());
        }

        let zero = self.take(|b| b == b'0')?;
        let hex = zero && self.take(|b| matches!(b, b'x' | b'X'))?;
        let digit = |b: u8| if hex { b.is_ascii_hexdigit() } else { b.is_ascii_digit() };
        let before = self.take_while(digit)?;
        let after = self.take(|b| b == b'.')? && self.take_while(digit)?;
        let marker = if hex { b'p' } else { b'e' };
        if (before || after || zero && !hex) && self.take(|b| b.eq_ignore_ascii_case(&marker))? {
            self.take(|b| matches!(b, b'+' | b'-'))?;
            self.take_while(|b| b.is_ascii_digit())?;
        }
        Ok(())
    }
}
