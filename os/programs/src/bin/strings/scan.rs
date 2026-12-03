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
    printing: bool,
}

impl Scanner {
    pub(super) fn new(minimum: u64) -> Self {
        Self { minimum, position: 0, prefix: Vec::new(), printing: false }
    }

    pub(super) fn push<E>(
        &mut self,
        bytes: &[u8],
        emit: &mut impl FnMut(Option<u64>, &[u8]) -> Result<(), E>,
    ) -> Result<(), Error<E>> {
        for span in bytes.chunk_by(|&left, &right| printable(left) == printable(right)) {
            let start = self.position;
            self.position = start.checked_add(span.len() as u64).ok_or(Error::Offset)?;
            if !printable(span[0]) {
                self.finish(emit)?;
            } else if self.printing {
                emit(None, span).map_err(Error::Output)?;
            } else if self.prefix.len() as u64 + span.len() as u64 >= self.minimum {
                let offset = start - self.prefix.len() as u64;
                if self.prefix.is_empty() {
                    emit(Some(offset), span).map_err(Error::Output)?;
                } else {
                    emit(Some(offset), &self.prefix).map_err(Error::Output)?;
                    emit(None, span).map_err(Error::Output)?;
                    self.prefix.clear();
                }
                self.printing = true;
            } else {
                self.prefix.try_reserve(span.len()).map_err(|_| Error::Memory)?;
                self.prefix.extend_from_slice(span);
            }
        }
        Ok(())
    }

    pub(super) fn finish<E>(
        &mut self,
        emit: &mut impl FnMut(Option<u64>, &[u8]) -> Result<(), E>,
    ) -> Result<(), Error<E>> {
        self.prefix.clear();
        if core::mem::take(&mut self.printing) {
            emit(None, b"\n").map_err(Error::Output)?;
        }
        Ok(())
    }
}

fn printable(byte: u8) -> bool {
    matches!(byte, b' '..=b'~')
}
