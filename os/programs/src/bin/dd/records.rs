use super::{
    characters::Conversion, encoding,
    options::{Encoding, Options, RecordMode},
};

/// Record boundaries are independent of input and output blocks.
pub struct Records {
    mode: Option<RecordMode>,
    encoding: Option<Encoding>,
    width: usize,
    used: usize,
    trailing_spaces: usize,
    overlong: bool,
    pub truncated: u64,
}

impl Records {
    pub fn new(options: &Options<'_>) -> Self {
        Self {
            mode: options.record, encoding: options.encoding,
            width: options.cbs,
            used: 0, trailing_spaces: 0, overlong: false, truncated: 0,
        }
    }

    pub fn padding(&self) -> u8 {
        match (self.mode, self.encoding) {
            (None, _) => 0,
            (_, Some(Encoding::Ascii)) => encoding::EBCDIC[b' ' as usize],
            _ => b' ',
        }
    }

    pub fn push<E>(
        &mut self,
        bytes: &mut [u8],
        characters: Option<&mut Conversion>,
        emit: &mut impl FnMut(&[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        if self.encoding == Some(Encoding::Ascii) {
            for byte in bytes.iter_mut() {
                *byte = encoding::ASCII[*byte as usize];
            }
        }
        let Some(characters) = characters else { return self.push_records(bytes, false, emit) };
        if self.mode == Some(RecordMode::Unblock) {
            // Count source bytes in fixed records before a mapping can change their width.
            self.push_records(bytes, false, &mut |part| characters.push(part, &mut |mapped| emit(mapped)))
        } else {
            characters.push(bytes, &mut |character| self.push_records(character, true, emit))
        }
    }

    fn push_records<E>(
        &mut self, bytes: &mut [u8], whole_character: bool,
        emit: &mut impl FnMut(&[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let Some(mode) = self.mode else { return emit(bytes) };
        let encode = match self.encoding {
            Some(Encoding::Ebcdic) => |byte| encoding::EBCDIC[byte as usize],
            Some(Encoding::Ibm) => encoding::ibm,
            _ => |byte| byte,
        };
        match mode {
            RecordMode::Block => {
                let mut lines = bytes.split_inclusive_mut(|&byte| byte == b'\n');
                for line in &mut lines {
                    let newline = line.ends_with(b"\n");
                    let length = line.len() - usize::from(newline);
                    let available = self.width - self.used;
                    let count = if self.overlong || (whole_character && length > available) {
                        0
                    } else {
                        length.min(available)
                    };
                    if count != 0 {
                        for byte in &mut line[..count] {
                            *byte = encode(*byte);
                        }
                        emit(&line[..count])?;
                        self.used += count;
                    }
                    if count != length && !self.overlong {
                        self.truncated += 1;
                        self.overlong = true;
                    }
                    if newline {
                        self.finish_block(encode(b' '), emit)?;
                    }
                }
            }
            RecordMode::Unblock => {
                let mut bytes = &bytes[..];
                while !bytes.is_empty() {
                    let count = bytes.len().min(self.width - self.used);
                    let (part, rest) = bytes.split_at(count);
                    if let Some(last) = part.iter().rposition(|&byte| byte != b' ') {
                        repeat(b' ', self.trailing_spaces, emit)?;
                        emit(&part[..=last])?;
                        self.trailing_spaces = count - last - 1;
                    } else {
                        self.trailing_spaces += count;
                    }
                    self.used += count;
                    if self.used == self.width {
                        self.finish_unblock(emit)?;
                    }
                    bytes = rest;
                }
            }
        }
        Ok(())
    }

    pub fn finish<E>(
        &mut self, characters: Option<&mut Conversion>, emit: &mut impl FnMut(&[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let Some(characters) = characters else { return self.finish_record(emit) };
        if self.mode == Some(RecordMode::Unblock) {
            self.finish_record(&mut |part| characters.push(part, &mut |mapped| emit(mapped)))?;
            characters.finish(&mut |mapped| emit(mapped))
        } else {
            characters.finish(&mut |byte| self.push_records(byte, true, emit))?;
            self.finish_record(emit)
        }
    }

    fn finish_record<E>(&mut self, emit: &mut impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        if self.used == 0 && !self.overlong {
            return Ok(());
        }
        match self.mode {
            Some(RecordMode::Block) => {
                let space = match self.encoding {
                    Some(Encoding::Ebcdic) | Some(Encoding::Ibm) => encoding::EBCDIC[b' ' as usize],
                    _ => b' ',
                };
                self.finish_block(space, emit)
            }
            Some(RecordMode::Unblock) => self.finish_unblock(emit),
            None => Ok(()),
        }
    }

    fn finish_block<E>(&mut self, space: u8, emit: &mut impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        repeat(space, self.width - self.used, emit)?;
        self.used = 0;
        self.overlong = false;
        Ok(())
    }

    fn finish_unblock<E>(&mut self, emit: &mut impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        emit(b"\n")?;
        self.used = 0;
        self.trailing_spaces = 0;
        Ok(())
    }
}

fn repeat<E>(byte: u8, mut count: usize, emit: &mut impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
    let block = [byte; 256];
    while count != 0 {
        let length = count.min(block.len());
        emit(&block[..length])?;
        count -= length;
    }
    Ok(())
}
