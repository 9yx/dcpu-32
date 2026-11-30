use crate::{message_atoms::MessageAtoms, EBADF, EINVAL, EMFILE};

pub const MESSAGE_CONTROL_PATH: &[u8] = b"/dev/usermsg";
const OPEN_REQUESTS: usize = 16;

pub fn clipboard_name_request(format: u32) -> [u8; 5] {
    let [a, b, c, d] = format.to_le_bytes();
    [0, a, b, c, d]
}

#[derive(Clone, Copy)]
enum Response {
    Atom(u32),
    ClipboardName(u32),
    Empty,
}

#[derive(Clone, Copy)]
struct Request {
    end: u64,
    response: Option<Response>,
}

pub(super) struct MessageControl<'a> {
    atoms: MessageAtoms<'a>,
    requests: [Option<Request>; OPEN_REQUESTS],
}

impl<'a> MessageControl<'a> {
    pub(super) fn new(storage: &'a mut [u8]) -> Self {
        Self {
            atoms: MessageAtoms::new(storage),
            requests: [None; OPEN_REQUESTS],
        }
    }

    pub(super) fn open(&mut self) -> Result<u8, u32> {
        let index = self.requests.iter().position(Option::is_none).ok_or(EMFILE)?;
        self.requests[index] = Some(Request { end: 0, response: None });
        Ok(index as u8)
    }

    pub(super) fn write(&mut self, index: u8, offset: u64, input: &[u8]) -> Result<usize, u32> {
        let request = self.requests.get_mut(usize::from(index)).and_then(Option::as_mut).ok_or(EBADF)?;
        if offset != 0 || request.response.is_some() {
            return Err(EINVAL);
        }
        let response = match input {
            [0, a, b, c, d] => {
                let format = u32::from_le_bytes([*a, *b, *c, *d]);
                if self.atoms.clipboard_name(format).is_empty() {
                    Response::Empty
                } else {
                    Response::ClipboardName(format)
                }
            }
            name => Response::Atom(self.atoms.register(name)?),
        };
        *request = Request { end: input.len() as u64, response: Some(response) };
        Ok(input.len())
    }

    pub(super) fn read(&self, index: u8, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let request = self.requests.get(usize::from(index)).copied().flatten().ok_or(EBADF)?;
        let at = offset.checked_sub(request.end).ok_or(EINVAL)?;
        let encoded;
        let response = match request.response.ok_or(EINVAL)? {
            Response::Atom(id) => {
                encoded = id.to_le_bytes();
                &encoded[..]
            }
            Response::ClipboardName(format) => self.atoms.clipboard_name(format),
            Response::Empty => &[],
        };
        let tail = &response[at.min(response.len() as u64) as usize..];
        let count = output.len().min(tail.len());
        output[..count].copy_from_slice(&tail[..count]);
        Ok(count)
    }

    pub(super) fn close(&mut self, index: u8) {
        if let Some(slot) = self.requests.get_mut(usize::from(index)) {
            *slot = None;
        }
    }
}
