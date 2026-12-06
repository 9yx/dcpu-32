use alloc::vec::Vec;

pub(super) enum Error<E> {
    Memory,
    Offset,
    Output(E),
}

pub(super) struct Scanner {
    minimum: u64,
    position: u64,
    prefix: Vec<u8>,
    prefix_characters: u64,
    printing: bool,
}

impl Scanner {
    pub(super) fn new(minimum: u64) -> Self {
        Self { minimum, position: 0, prefix: Vec::new(), prefix_characters: 0, printing: false }
    }

    pub(super) fn push<E>(
        &mut self,
        bytes: &[u8],
        decode: &impl Fn(&[u8]) -> Option<(usize, bool)>,
        emit: &mut impl FnMut(Option<u64>, &[u8]) -> Result<(), E>,
    ) -> Result<usize, Error<E>> {
        let mut rest = bytes;
        while !rest.is_empty() {
            let Some((width, printable)) = decode(rest) else { break };
            let (character, next) = rest.split_at(width);
            rest = next;
            let start = self.position;
            self.position = start.checked_add(width as u64).ok_or(Error::Offset)?;
            if !printable {
                self.finish(emit)?;
            } else if self.printing {
                emit(None, character).map_err(Error::Output)?;
            } else if self.prefix_characters + 1 == self.minimum {
                let offset = start - self.prefix.len() as u64;
                if self.prefix.is_empty() {
                    emit(Some(offset), character).map_err(Error::Output)?;
                } else {
                    emit(Some(offset), &self.prefix).map_err(Error::Output)?;
                    self.prefix.clear();
                    emit(None, character).map_err(Error::Output)?;
                }
                self.printing = true;
            } else {
                self.prefix.try_reserve(width).map_err(|_| Error::Memory)?;
                self.prefix.extend_from_slice(character);
                self.prefix_characters += 1;
            }
        }
        Ok(bytes.len() - rest.len())
    }

    pub(super) fn finish<E>(
        &mut self,
        emit: &mut impl FnMut(Option<u64>, &[u8]) -> Result<(), E>,
    ) -> Result<(), Error<E>> {
        self.prefix.clear();
        self.prefix_characters = 0;
        if core::mem::take(&mut self.printing) {
            emit(None, b"\n").map_err(Error::Output)?;
        }
        Ok(())
    }
}
