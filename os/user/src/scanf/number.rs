//! Consume the longest prefix of a numeric input item using one lookahead element.

use super::{ascii, Input, Scratch};

pub(super) struct Field<'a, T, F, S> {
    pub input: &'a mut Input<T, F>,
    pub scratch: &'a mut S,
    pub remaining: usize,
}

impl<T: Copy + Default + Into<i32>, F: FnMut() -> Result<Option<T>, u32>, S: Scratch<T>> Field<'_, T, F, S> {
    fn take(&mut self, accept: impl FnOnce(T) -> bool) -> Result<bool, u32> {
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

    pub(super) fn take_while(&mut self, accept: impl Fn(T) -> bool) -> Result<bool, u32> {
        let mut matched = false;
        while self.take(&accept)? {
            matched = true;
        }
        Ok(matched)
    }

    fn take_ascii(&mut self, accept: impl FnOnce(u8) -> bool) -> Result<bool, u32> {
        self.take(|value| accept(ascii(value)))
    }

    fn take_ascii_while(&mut self, accept: impl Fn(u8) -> bool) -> Result<bool, u32> {
        self.take_while(|value| accept(ascii(value)))
    }

    pub(super) fn integer(&mut self, mut base: i32) -> Result<(), u32> {
        self.take_ascii(|b| matches!(b, b'+' | b'-'))?;
        if matches!(base, 0 | 16) && self.take_ascii(|b| b == b'0')? {
            if self.take_ascii(|b| matches!(b, b'x' | b'X'))? {
                base = 16;
            } else if base == 0 {
                base = 8;
            }
        }
        if base == 0 {
            base = 10;
        }
        self.take_ascii_while(|byte| (byte as char).is_digit(base as u32))?;
        Ok(())
    }

    fn rest(&mut self, suffix: &[u8]) -> Result<bool, u32> {
        for &expected in suffix {
            if !self.take_ascii(|byte| byte.eq_ignore_ascii_case(&expected))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn floating(&mut self, radix: &[T]) -> Result<(), u32>
    where
        T: PartialEq,
    {
        self.take_ascii(|b| matches!(b, b'+' | b'-'))?;
        if self.take_ascii(|b| b.eq_ignore_ascii_case(&b'i'))? {
            if self.rest(b"nf")? && self.take_ascii(|b| b.eq_ignore_ascii_case(&b'i'))? {
                self.rest(b"nity")?;
            }
            return Ok(());
        }
        if self.take_ascii(|b| b.eq_ignore_ascii_case(&b'n'))? {
            if self.rest(b"an")? && self.take_ascii(|b| b == b'(')? {
                self.take_ascii_while(|b| b.is_ascii_alphanumeric() || b == b'_')?;
                self.take_ascii(|b| b == b')')?;
            }
            return Ok(());
        }

        let zero = self.take_ascii(|b| b == b'0')?;
        let hex = zero && self.take_ascii(|b| matches!(b, b'x' | b'X'))?;
        let digit = |b: u8| if hex { b.is_ascii_hexdigit() } else { b.is_ascii_digit() };
        let before = self.take_ascii_while(digit)?;
        let mut after = false;
        if self.take(|unit| unit == radix[0])? {
            for &expected in &radix[1..] {
                if !self.take(|unit| unit == expected)? {
                    return Ok(());
                }
            }
            after = self.take_ascii_while(digit)?;
        }
        let marker = if hex { b'p' } else { b'e' };
        if (before || after || zero && !hex) && self.take_ascii(|b| b.eq_ignore_ascii_case(&marker))? {
            self.take_ascii(|b| matches!(b, b'+' | b'-'))?;
            self.take_ascii_while(|b| b.is_ascii_digit())?;
        }
        Ok(())
    }
}
