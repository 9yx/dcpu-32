//! DNS query and answer encoding independent of the guest socket transport.

use core::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const HEADER: usize = 12;
const IN: u16 = 1;
const CNAME: u16 = 5;
pub const QUERY_MAX: usize = HEADER + 255 + 4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Name {
    wire: [u8; 255],
    len: usize,
}

impl Name {
    const ROOT: Self = Self { wire: [0; 255], len: 1 };

    pub fn from_text(text: &[u8]) -> Option<Self> {
        let text = text.strip_suffix(b".").unwrap_or(text);
        let mut name = Self::ROOT;
        for label in text.split(|&byte| byte == b'.') {
            name.append(label)?;
        }
        Some(name)
    }

    pub fn with_suffix(mut self, suffix: Self) -> Option<Self> {
        let start = self.len - 1;
        let end = start + suffix.len;
        self.wire.get_mut(start..end)?.copy_from_slice(&suffix.wire[..suffix.len]);
        self.len = end;
        Some(self)
    }

    pub fn reverse(address: IpAddr) -> Self {
        let mut name = Self::ROOT;
        match address {
            IpAddr::V4(address) => {
                for octet in address.octets().into_iter().rev() {
                    let digits = [b'0' + octet / 100, b'0' + octet / 10 % 10, b'0' + octet % 10];
                    let start = if octet >= 100 { 0 } else if octet >= 10 { 1 } else { 2 };
                    name.append(&digits[start..]).unwrap();
                }
                name.append(b"in-addr").unwrap();
            }
            IpAddr::V6(address) => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                for octet in address.octets().into_iter().rev() {
                    name.append(&[HEX[usize::from(octet & 15)]]).unwrap();
                    name.append(&[HEX[usize::from(octet >> 4)]]).unwrap();
                }
                name.append(b"ip6").unwrap();
            }
        }
        name.append(b"arpa").unwrap();
        name
    }

    fn append(&mut self, label: &[u8]) -> Option<()> {
        if !(1..=63).contains(&label.len())
            || !label.iter().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return None;
        }
        let start = self.len - 1;
        let end = self.len + label.len();
        let target = self.wire.get_mut(start..=end)?;
        target[0] = label.len() as u8;
        for (target, byte) in target[1..=label.len()].iter_mut().zip(label) {
            *target = byte.to_ascii_lowercase();
        }
        target[label.len() + 1] = 0;
        self.len = end + 1;
        Some(())
    }

    fn decode(packet: &[u8], cursor: &mut usize) -> Option<Self> {
        let mut name = Self::ROOT;
        let mut position = *cursor;
        let mut after_pointer = None;
        let mut pointers = 0;
        loop {
            let tag = *packet.get(position)?;
            match tag {
                0 => {
                    *cursor = after_pointer.unwrap_or(position + 1);
                    return Some(name);
                }
                1..=63 => {
                    let end = position + 1 + usize::from(tag);
                    name.append(packet.get(position + 1..end)?)?;
                    position = end;
                }
                0xc0..=0xff => {
                    let pointer = usize::from(word(packet, position)? & 0x3fff);
                    pointers += 1;
                    if pointer < HEADER || pointer >= position || pointers > 32 {
                        return None;
                    }
                    after_pointer.get_or_insert(position + 2);
                    position = pointer;
                }
                _ => return None,
            }
        }
    }

    pub fn to_text(self, output: &mut [u8; 255]) -> &[u8] {
        let mut tail = &self.wire[..self.len];
        let mut length = 0;
        while tail[0] != 0 {
            let count = usize::from(tail[0]);
            if length != 0 {
                output[length] = b'.';
                length += 1;
            }
            output[length..length + count].copy_from_slice(&tail[1..=count]);
            length += count;
            tail = &tail[count + 1..];
        }
        &output[..length]
    }
}

#[derive(Clone, Copy)]
#[repr(u16)]
pub enum RecordType {
    A = 1,
    Ptr = 12,
    Aaaa = 28,
}

pub fn query(id: u16, name: Name, kind: RecordType, output: &mut [u8; QUERY_MAX]) -> &[u8] {
    output[..HEADER].fill(0);
    output[..2].copy_from_slice(&id.to_be_bytes());
    output[2] = 1;
    output[5] = 1;
    let end = HEADER + name.len;
    output[HEADER..end].copy_from_slice(&name.wire[..name.len]);
    output[end..end + 2].copy_from_slice(&(kind as u16).to_be_bytes());
    output[end + 2..end + 4].copy_from_slice(&IN.to_be_bytes());
    &output[..end + 4]
}

pub struct Addresses {
    pub canonical: Name,
    addresses: [Option<IpAddr>; 16],
    len: usize,
}

impl Addresses {
    pub fn iter(&self) -> impl Iterator<Item = IpAddr> + '_ {
        self.addresses[..self.len].iter().flatten().copied()
    }
}

pub enum Response {
    Truncated,
    NoName,
    Retry,
    Failure,
    Alias(Name),
    Pointer(Name),
    Addresses(Addresses),
}

pub fn response(packet: &[u8], id: u16, name: Name, kind: RecordType) -> Option<Response> {
    let flags = word(packet, 2)?;
    if word(packet, 0)? != id || flags & 0xf800 != 0x8000 || word(packet, 4)? != 1 {
        return None;
    }
    let mut start = HEADER;
    if Name::decode(packet, &mut start)? != name || word(packet, start)? != kind as u16
        || word(packet, start + 2)? != IN
    {
        return None;
    }
    start += 4;
    if flags & 0x0200 != 0 {
        return Some(Response::Truncated);
    }
    match flags & 15 {
        0 => (),
        3 => return Some(Response::NoName),
        2 | 5 => return Some(Response::Retry),
        _ => return Some(Response::Failure),
    }
    let records = usize::from(word(packet, 6)?);
    let mut canonical = name;
    for _ in 0..=16 {
        let mut addresses = Addresses { canonical, addresses: [None; 16], len: 0 };
        let mut alias = None;
        let mut pointer = None;
        let mut cursor = start;
        for _ in 0..records {
            let owner = Name::decode(packet, &mut cursor)?;
            let record_type = word(packet, cursor)?;
            let class = word(packet, cursor + 2)?;
            let length = usize::from(word(packet, cursor + 8)?);
            let start = cursor + 10;
            cursor = start + length;
            let data = packet.get(start..cursor)?;
            if owner != canonical || class != IN {
                continue;
            }
            if record_type == CNAME {
                let mut position = start;
                let target = Name::decode(packet, &mut position)?;
                if position != cursor || alias.is_some_and(|alias| alias != target) {
                    return None;
                }
                alias = Some(target);
            } else if record_type == kind as u16 {
                let address = match kind {
                    RecordType::A => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(data).ok()?)),
                    RecordType::Aaaa => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(data).ok()?)),
                    RecordType::Ptr => {
                        let mut position = start;
                        let target = Name::decode(packet, &mut position)?;
                        if position != cursor || target == Name::ROOT {
                            return None;
                        }
                        pointer.get_or_insert(target);
                        continue;
                    }
                };
                if addresses.len < addresses.addresses.len() && !addresses.addresses[..addresses.len].contains(&Some(address)) {
                    addresses.addresses[addresses.len] = Some(address);
                    addresses.len += 1;
                }
            }
        }
        if let Some(target) = pointer {
            return Some(Response::Pointer(target));
        }
        if addresses.len != 0 {
            return Some(Response::Addresses(addresses));
        }
        let Some(next) = alias else {
            return Some(if canonical == name { Response::NoName } else { Response::Alias(canonical) });
        };
        canonical = next;
    }
    Some(Response::Failure)
}

fn word(packet: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(packet.get(offset..offset + 2)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_the_question_and_rejects_a_forward_compression_pointer() {
        let name = Name::from_text(b"Example.test.").unwrap();
        let mut packet = [0; QUERY_MAX];
        let end = query(17, name, RecordType::A, &mut packet).len();
        packet[2] = 0x83;
        assert!(matches!(response(&packet[..end], 17, name, RecordType::A), Some(Response::Truncated)));
        assert!(response(&packet[..end], 18, name, RecordType::A).is_none());
        assert!(response(&packet[..end], 17, name, RecordType::Aaaa).is_none());
        packet[HEADER] = 0xc0;
        packet[HEADER + 1] = (HEADER + 2) as u8;
        assert!(response(&packet[..end], 17, name, RecordType::A).is_none());
    }
}
