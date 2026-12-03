use alloc::{borrow::Cow, vec::Vec};

use dcpu32_user::{
    message_catalog::{word, Layout, ENTRY, HEADER, MAGIC, MESSAGE_MAX, SET_MAX, TEXT_MAX},
    EINVAL, ENOMEM, EOVERFLOW,
};

pub struct Message<'a> {
    pub set: u32,
    pub number: u32,
    pub text: Cow<'a, [u8]>,
}

impl Message<'_> {
    pub fn key(&self) -> (u32, u32) {
        (self.set, self.number)
    }
}

/// Decode the little-endian index used by catgets, returning messages in key order.
pub fn decode(bytes: &[u8]) -> Result<Vec<Message<'_>>, u32> {
    let layout = Layout::parse(bytes).ok_or(EINVAL)?;
    let table = &bytes[HEADER..HEADER + (layout.text_offset() - HEADER) / 2];
    let mut keys = Vec::new();
    for (index, entry) in table.chunks_exact(ENTRY).enumerate() {
        let key = word(entry);
        if key == 0 {
            continue;
        }
        let set = key - 1;
        let number = word(&entry[4..]);
        if !(1..=SET_MAX).contains(&set) || !(1..=MESSAGE_MAX).contains(&number)
            || column(set, number, layout.columns()) != index % layout.columns()
        {
            return Err(EINVAL);
        }
        keys.try_reserve(1).map_err(|_| ENOMEM)?;
        keys.push((word(&entry[8..]) as usize, set, number));
    }
    keys.sort_unstable();

    let mut messages = Vec::new();
    messages.try_reserve_exact(keys.len()).map_err(|_| ENOMEM)?;
    let text = &bytes[layout.text_offset()..];
    let mut end = None;
    for (at, set, number) in keys {
        // Offsets can share a terminator. Scan each range at most once.
        if end.is_none_or(|end| end < at) {
            let tail = &text[at..];
            let length = tail.iter().take(TEXT_MAX + 1).position(|&byte| byte == 0).ok_or(EINVAL)?;
            end = Some(at + length);
        }
        messages.push(Message { set, number, text: Cow::Borrowed(&text[at..end.unwrap()]) });
    }
    messages.sort_unstable_by_key(Message::key);
    if messages.windows(2).any(|pair| pair[0].key() == pair[1].key()) {
        return Err(EINVAL);
    }
    Ok(messages)
}

/// Encode sorted messages as a GNU catalog, including both endian index planes.
pub fn encode(messages: &[Message<'_>]) -> Result<Vec<u8>, u32> {
    let mut text_length = 0usize;
    for message in messages {
        if !(1..=SET_MAX).contains(&message.set) || !(1..=MESSAGE_MAX).contains(&message.number)
            || message.text.len() > TEXT_MAX || message.text.contains(&0)
        {
            return Err(EINVAL);
        }
        text_length = text_length.checked_add(message.text.len() + 1).ok_or(EOVERFLOW)?;
    }
    if messages.windows(2).any(|pair| pair[0].key() >= pair[1].key()) {
        return Err(EINVAL);
    }

    let (columns, depth) = dimensions(messages)?;
    let plane = columns.checked_mul(depth).and_then(|n| n.checked_mul(ENTRY)).ok_or(EOVERFLOW)?;
    let text = plane.checked_mul(2).and_then(|n| n.checked_add(HEADER)).ok_or(EOVERFLOW)?;
    let total = text.checked_add(text_length).filter(|&n| n <= isize::MAX as usize).ok_or(EOVERFLOW)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(total).map_err(|_| ENOMEM)?;
    bytes.resize(text, 0);
    for (word, value) in bytes[..HEADER].chunks_exact_mut(4).zip([MAGIC, columns as u32, depth as u32]) {
        word.copy_from_slice(&value.to_le_bytes());
    }
    let mut occupied = Vec::new();
    occupied.try_reserve_exact(columns).map_err(|_| ENOMEM)?;
    occupied.resize(columns, 0usize);
    for message in messages {
        let col = column(message.set, message.number, columns);
        let at = HEADER + (occupied[col] * columns + col) * ENTRY;
        occupied[col] += 1;
        let words = [message.set + 1, message.number, (bytes.len() - text) as u32];
        for (index, value) in words.into_iter().enumerate() {
            let start = at + index * 4;
            bytes[start..start + 4].copy_from_slice(&value.to_le_bytes());
            bytes[start + plane..start + plane + 4].copy_from_slice(&value.to_be_bytes());
        }
        bytes.extend_from_slice(&message.text);
        bytes.push(0);
    }
    Ok(bytes)
}

fn column(set: u32, number: u32, columns: usize) -> usize {
    (set + 1).wrapping_mul(number) as usize % columns
}

fn dimensions(messages: &[Message<'_>]) -> Result<(usize, usize), u32> {
    let count = messages.len().max(1);
    let mut best = (1, count);
    // Keep at most twice as many slots as messages, even for colliding keys.
    // Prefer a small collision depth, then a smaller table.
    let max_columns = (count | 1).checked_add(2).ok_or(EOVERFLOW)?;
    let mut counts = Vec::new();
    counts.try_reserve_exact(max_columns).map_err(|_| ENOMEM)?;
    counts.resize(max_columns, 0usize);
    for cols in [(count / 2) | 1, count | 1, max_columns] {
        counts[..cols].fill(0);
        let mut depth = 1;
        for message in messages {
            let count = &mut counts[column(message.set, message.number, cols)];
            *count += 1;
            depth = depth.max(*count);
        }
        if cols.checked_mul(depth).is_some_and(|slots| slots <= count.saturating_mul(2))
            && (depth, cols * depth) < (best.1, best.0 * best.1)
        {
            best = (cols, depth);
        }
    }
    Ok(best)
}
