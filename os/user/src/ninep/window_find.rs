use crate::{
    session_windows::{SessionWindows, MAX_WINDOWS, USER_WINDOW_CAPTION_BYTES, USER_WINDOW_CLASS_BYTES},
    EBADF, EINVAL, EMFILE,
};
use super::child_layers::ChildLayers;

pub const USER_WINDOW_FIND_PATH: &[u8] = b"/dev/userfind";
pub const USER_WINDOW_NAME_WILDCARD: u8 = 0xff;
pub const USER_WINDOW_FIND_REPLY_BYTES: usize = 8;
pub const USER_WINDOW_FIND_CANDIDATES: u8 = 0xfe;
pub const USER_WINDOW_FIND_LONG_CLASS: u8 = 0xfc;
pub const USER_WINDOW_FIND_POINT: u8 = 0xfd;
pub const USER_WINDOW_FIND_OEM_CLASS: u8 = 0x80;
pub const USER_WINDOW_CANDIDATE_BYTES: usize = USER_WINDOW_FIND_REPLY_BYTES + 1 + USER_WINDOW_CAPTION_BYTES;

enum Request {
    Waiting,
    Answer { offset: u64, bytes: [u8; USER_WINDOW_FIND_REPLY_BYTES] },
    Candidates { offset: u64, ids: [u32; MAX_WINDOWS], count: usize, with_caption: bool },
}

pub(super) struct WindowFind {
    requests: [Option<Request>; 16],
}

impl WindowFind {
    pub(super) const fn new() -> Self {
        Self { requests: [const { None }; 16] }
    }

    pub(super) fn open(&mut self) -> Result<u8, u32> {
        let slot = self.requests.iter().position(Option::is_none).ok_or(EMFILE)?;
        self.requests[slot] = Some(Request::Waiting);
        Ok(slot as u8)
    }

    pub(super) fn write(
        &mut self, slot: u8, offset: u64, bytes: &[u8], windows: &SessionWindows,
        layers: Option<&ChildLayers>, known_atom: impl Fn(&[u8]) -> bool,
    ) -> Result<usize, u32> {
        let request = self.requests[slot as usize].as_mut().ok_or(EBADF)?;
        if offset != 0 || !matches!(request, Request::Waiting) {
            return Err(EINVAL);
        }
        if bytes.first() == Some(&USER_WINDOW_FIND_POINT) {
            let (&x, y) = bytes[1..].split_first_chunk::<4>().ok_or(EINVAL)?;
            let y = <[u8; 4]>::try_from(y).map_err(|_| EINVAL)?;
            *request = point_candidates(bytes.len(), windows, i32::from_le_bytes(x), i32::from_le_bytes(y), layers);
            return Ok(bytes.len());
        }
        let (&[class_len, caption_len], keys) = bytes.split_first_chunk::<2>().ok_or(EINVAL)?;
        if class_len == USER_WINDOW_FIND_CANDIDATES {
            let (class, rest) = read_class(keys, caption_len, windows, &known_atom)?;
            if !rest.is_empty() {
                return Err(EINVAL);
            }
            *request = candidate_request(bytes.len(), windows.named_top_level(class), true);
            return Ok(bytes.len());
        }
        let (class, keys) = read_class(keys, class_len, windows, &known_atom)?;
        let (caption, rest) = read_key(keys, caption_len, USER_WINDOW_CAPTION_BYTES)?;
        if !rest.is_empty() {
            return Err(EINVAL);
        }
        *request = answer(bytes.len(), windows.find_top_level(class, caption));
        Ok(bytes.len())
    }

    pub(super) fn read(&self, slot: u8, offset: u64, output: &mut [u8], windows: &SessionWindows) -> Result<usize, u32> {
        match self.requests[slot as usize].as_ref().ok_or(EBADF)? {
            Request::Waiting => Err(EINVAL),
            Request::Answer { offset: start, bytes } => {
                let position = offset.checked_sub(*start).ok_or(EINVAL)?.min(bytes.len() as u64) as usize;
                let bytes = &bytes[position..];
                let count = output.len().min(bytes.len());
                output[..count].copy_from_slice(&bytes[..count]);
                Ok(count)
            }
            Request::Candidates { offset: start, ids, count, with_caption } => {
                let record_bytes = if *with_caption { USER_WINDOW_CANDIDATE_BYTES } else { USER_WINDOW_FIND_REPLY_BYTES };
                let position = offset.checked_sub(*start).ok_or(EINVAL)?;
                if position % record_bytes as u64 != 0 {
                    return Err(EINVAL);
                }
                let index = position / record_bytes as u64;
                if index >= *count as u64 {
                    return Ok(0);
                }
                let record = output.get_mut(..record_bytes).ok_or(EINVAL)?;
                record.fill(0);
                let id = ids[index as usize];
                if *with_caption {
                    if let Some(window) = windows.candidate(id) {
                        write_identity(record, window.process, id);
                        if let Some(caption) = window.caption {
                            record[8] = caption.len() as u8;
                            record[9..9 + caption.len()].copy_from_slice(caption);
                        } else {
                            record[8] = USER_WINDOW_NAME_WILDCARD;
                        }
                    }
                } else if let Some(process) = windows.published_process(id) {
                    write_identity(record, process, id);
                }
                Ok(record.len())
            }
        }
    }

    pub(super) fn close(&mut self, slot: u8) {
        self.requests[slot as usize] = None;
    }
}

fn point_candidates(
    offset: usize, windows: &SessionWindows, x: i32, y: i32,
    layers: Option<&ChildLayers>,
) -> Request {
    let mut ids = [0; MAX_WINDOWS];
    let mut count = 0;
    let mut ranked = [(0, 0, 0); MAX_WINDOWS];
    // Each child is eligible under its nearest published top-level ancestor only.
    for root in windows.top_levels_at(x, y) {
        let mut children = 0;
        let foreign = windows.foreign_pointer_candidates(root, x, y, |window| {
            layers.is_none_or(|layers| layers.covers_pointer(window, x, y))
        });
        let local = layers.into_iter().flat_map(|layers| layers.base_point_candidates(windows, root, x, y));
        for candidate in foreign.chain(local) {
            if !ranked[..children].contains(&candidate) {
                ranked[children] = candidate;
                children += 1;
            }
        }
        ranked[..children].sort_unstable_by(|&left, &right| windows.compare_branches(left, right));
        for &(_, id, _) in ranked[..children].iter().rev() {
            ids[count] = id;
            count += 1;
        }
        ids[count] = root.1;
        count += 1;
    }
    Request::Candidates { offset: offset as u64, ids, count, with_caption: false }
}

fn answer(offset: usize, identity: Option<(u32, u32)>) -> Request {
    let (process, window) = identity.unwrap_or_default();
    let mut bytes = [0; USER_WINDOW_FIND_REPLY_BYTES];
    write_identity(&mut bytes, process, window);
    Request::Answer { offset: offset as u64, bytes }
}

fn write_identity(bytes: &mut [u8], process: u32, window: u32) {
    bytes[..4].copy_from_slice(&process.to_le_bytes());
    bytes[4..8].copy_from_slice(&window.to_le_bytes());
}

fn candidate_request(offset: usize, candidates: impl Iterator<Item = u32>, with_caption: bool) -> Request {
    let mut ids = [0; MAX_WINDOWS];
    let mut count = 0;
    for (slot, id) in ids.iter_mut().zip(candidates) {
        *slot = id;
        count += 1;
    }
    Request::Candidates { offset: offset as u64, ids, count, with_caption }
}

fn read_key(bytes: &[u8], length: u8, max: usize) -> Result<(Option<&[u8]>, &[u8]), u32> {
    if length == USER_WINDOW_NAME_WILDCARD {
        return Ok((None, bytes));
    }
    let length = usize::from(length);
    let (key, rest) = bytes.split_at_checked(length).ok_or(EINVAL)?;
    if length > max || key.contains(&0) {
        return Err(EINVAL);
    }
    Ok((Some(key), rest))
}

fn read_class<'a>(
    bytes: &'a [u8], length: u8, windows: &SessionWindows, known_atom: impl Fn(&[u8]) -> bool,
) -> Result<(Option<&'a [u8]>, &'a [u8]), u32> {
    if length == USER_WINDOW_FIND_LONG_CLASS {
        let (&len, bytes) = bytes.split_first().ok_or(EINVAL)?;
        let (key, rest) = bytes.split_at_checked(usize::from(len)).ok_or(EINVAL)?;
        if key.len() <= USER_WINDOW_CLASS_BYTES || key.contains(&0) { return Err(EINVAL); }
        return Ok((known_atom(key).then_some(key), rest));
    }
    let oem = length != USER_WINDOW_NAME_WILDCARD && length & USER_WINDOW_FIND_OEM_CLASS != 0;
    let length = if oem { length & !USER_WINDOW_FIND_OEM_CLASS } else { length };
    let (class, rest) = read_key(bytes, length, USER_WINDOW_CLASS_BYTES)?;
    Ok((class.filter(|name| !oem || windows.known_class(name) || known_atom(name)), rest))
}
