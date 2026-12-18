//! PMWIN desktop calls shared by the graphics and tablet profiles.
pub const SEND_PATH: &[u8] = b"/dev/pmsend";
pub const QUERY_SYS_VALUE: u32 = 52;
pub const SET_SYS_VALUE: u32 = 53;
pub const DESKTOP_ALARM: u32 = 54;
pub const SEND_RESULT_BYTES: usize = 8;

use crate::{EBADF, EBUSY, EINVAL, ENOSPC};
pub const SETTINGS: [(&[u8], i32, i32, i32); 3] = [
    (b"swap", 0, 0, 1),
    (b"double-click", 1, 1, 10_000),
    (b"blink", 9, 0, 10_000),
];

pub fn request(operation: u32, index: i32, value: Option<i32>) -> [u8; 16] {
    let mut bytes = [0; 16];
    for (dst, word) in bytes.chunks_exact_mut(4).zip([
        index as u32,
        operation,
        1,
        value.unwrap_or_default() as u32,
    ]) {
        dst.copy_from_slice(&word.to_le_bytes());
    }
    bytes
}

#[derive(Clone, Copy)]
enum Call {
    Free,
    Ready,
    Reply(i32),
}

// Each open descriptor owns its reply. Settings live until session teardown.
pub(super) struct Desktop {
    values: [i32; 3],
    calls: [Call; 16],
}

impl Desktop {
    pub(super) const fn new() -> Self {
        Self {
            values: [0, 500, 500],
            calls: [Call::Free; 16],
        }
    }

    pub(super) fn open(&mut self) -> Result<u8, u32> {
        let i = self
            .calls
            .iter()
            .position(|v| matches!(v, Call::Free))
            .ok_or(ENOSPC)?;
        self.calls[i] = Call::Ready;
        Ok(i as u8)
    }

    pub(super) fn pending(&self, slot: u8) -> i64 {
        if matches!(self.calls[slot as usize], Call::Reply(_)) {
            SEND_RESULT_BYTES as i64
        } else {
            0
        }
    }

    pub(super) fn close(&mut self, slot: u8) {
        self.calls[slot as usize] = Call::Free;
    }

    pub(super) fn write(&mut self, slot: u8, offset: u64, input: &[u8]) -> Result<usize, u32> {
        let call = &mut self.calls[slot as usize];
        match call {
            Call::Free => return Err(EBADF),
            Call::Reply(_) => return Err(EBUSY),
            Call::Ready => (),
        }
        let ([index, op, desktop, rest @ ..], []) = input.as_chunks::<4>() else {
            return Err(EINVAL);
        };
        if offset != 0 || u32::from_le_bytes(*desktop) != 1 {
            return Err(EINVAL);
        }
        let index = i32::from_le_bytes(*index);
        let setting = SETTINGS.iter().position(|s| s.1 == index);
        let result = match (u32::from_le_bytes(*op), rest) {
            (QUERY_SYS_VALUE, []) => self.values[setting.ok_or(EINVAL)?],
            (SET_SYS_VALUE, [val]) => {
                let i = setting.ok_or(EINVAL)?;
                let value = i32::from_le_bytes(*val);
                let (_, _, min, max) = SETTINGS[i];
                if !(min..=max).contains(&value) {
                    return Err(EINVAL);
                }
                self.values[i] = value;
                1
            }
            // No speaker backend is registered on this board.
            (DESKTOP_ALARM, []) if u16::try_from(index).is_ok() => 0,
            _ => return Err(EINVAL),
        };
        *call = Call::Reply(result);
        Ok(input.len())
    }

    pub(super) fn read(&mut self, slot: u8, _offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let call = &mut self.calls[slot as usize];
        let Call::Reply(value) = *call else {
            return Err(EBADF);
        };
        let out = output.get_mut(..SEND_RESULT_BYTES).ok_or(EINVAL)?;
        out[..4].fill(0);
        out[4..].copy_from_slice(&value.to_le_bytes());
        *call = Call::Ready;
        Ok(out.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ninep::{Client, Session, StandardDevices, Walk},
        O_RDWR,
    };
    #[test]
    fn pm_desktop_keeps_replies_private_and_settings_shared() {
        let mut server = Session::new(StandardDevices::EMPTY.with_pm_settings(), 512);
        let mut packet = [0; 512];
        let mut client = Client::new(&mut packet, |buf: &mut [u8], len| {
            let mut input = [0; 512];
            input[..len].copy_from_slice(&buf[..len]);
            server
                .handle_for_process(&input[..len], buf, 7)
                .map_err(|_| EINVAL)
        });
        client.negotiate().unwrap();
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let mut open = || {
            let Walk::Complete { fid, .. } = client.walk(root, &[b"pmsend"]).unwrap() else {
                panic!()
            };
            client.open(fid, O_RDWR).unwrap()
        };
        let a = open();
        let b = open();
        let query = request(QUERY_SYS_VALUE, 1, None);
        let mut out = [0; 8];
        client.write(a, 0, &query[..12]).unwrap();
        assert_eq!(client.getattr(a.fid, 1).unwrap().1.st_size, 8);
        assert_eq!(
            client.write(b, 0, &request(SET_SYS_VALUE, 1, Some(0))),
            Err(EINVAL)
        );
        client
            .write(b, 0, &request(SET_SYS_VALUE, 1, Some(379)))
            .unwrap();
        assert_eq!(client.write(a, 0, &query[..12]), Err(EBUSY));
        client.read(b, 16, &mut out).unwrap();
        assert_eq!(out, [0, 0, 0, 0, 1, 0, 0, 0]);
        client.read(a, 12, &mut out).unwrap();
        assert_eq!(client.getattr(a.fid, 1).unwrap().1.st_size, 0);
        assert_eq!(&out[4..], &500i32.to_le_bytes());
        client.write(a, 0, &query[..12]).unwrap();
        assert_eq!(client.getattr(a.fid, 1).unwrap().1.st_size, 8);
        client.read(a, 12, &mut out).unwrap();
        assert_eq!(client.getattr(a.fid, 1).unwrap().1.st_size, 0);
        assert_eq!(&out[4..], &379i32.to_le_bytes());
        client.clunk(a.fid).unwrap();
        client.clunk(b.fid).unwrap();
    }
}
