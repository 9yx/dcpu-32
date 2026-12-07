//! Marshal Linux bpf_attr and its nested pointers into one bounded IPC request.
use crate::{protocol::LINUX_BPF, transport, E2BIG, EFAULT, EINVAL, EIO, EOPNOTSUPP};
const HEADER: usize = 12;
const FRAME: usize = dcpu32_os_abi::IO_BUFFER_MAX;

fn read(mut address: u32, dst: &mut [u8]) -> Result<(), u32> {
    for chunk in dst.chunks_mut(16) {
        if address == 0 {
            return Err(EFAULT);
        }
        let reply = transport::invoke(
            dcpu32_os_abi::READ_USER_WORDS,
            address,
            [chunk.len() as u32, 0, 0, 0],
        );
        if reply.status != 0 {
            return Err(reply.words[0]);
        }
        let bytes = reply.words.map(u32::to_le_bytes);
        chunk.copy_from_slice(&bytes.as_flattened()[..chunk.len()]);
        address = address.checked_add(chunk.len() as u32).ok_or(EFAULT)?;
    }
    Ok(())
}
// Linux accepts a zero-filled extension to a known UAPI structure.
fn read_extensible(address: u32, size: usize, fields: &mut [u8]) -> Result<(), u32> {
    if size > 4096 {
        return Err(E2BIG);
    }
    let known = size.min(fields.len());
    read(address, &mut fields[..known])?;
    let mut tail = known;
    while tail < size {
        let mut extra = [0; 16];
        let count = (size - tail).min(extra.len());
        read(
            address.checked_add(tail as u32).ok_or(EFAULT)?,
            &mut extra[..count],
        )?;
        if extra != [0; 16] {
            return Err(E2BIG);
        }
        tail += count;
    }
    Ok(())
}
fn write(mut address: u32, src: &[u8]) -> Result<(), u32> {
    for chunk in src.chunks(12) {
        if address == 0 {
            return Err(EFAULT);
        }
        let mut bytes = [0u8; 12];
        bytes[..chunk.len()].copy_from_slice(chunk);
        let reply = transport::invoke(
            dcpu32_os_abi::WRITE_USER_WORDS,
            address,
            [
                chunk.len() as u32,
                word(&bytes, 0),
                word(&bytes, 4),
                word(&bytes, 8),
            ],
        );
        if reply.status != 0 {
            return Err(reply.words[0]);
        }
        address = address.checked_add(chunk.len() as u32).ok_or(EFAULT)?;
    }
    Ok(())
}
fn word(bytes: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap())
}
fn ptr(bytes: &[u8], off: usize) -> Result<u32, u32> {
    if word(bytes, off + 4) != 0 {
        return Err(EFAULT);
    }
    Ok(word(bytes, off))
}
fn header(frame: &mut [u8], cmd: u32, fd: u32, flags: u32) {
    frame[..HEADER].copy_from_slice([cmd, fd, flags].map(u32::to_le_bytes).as_flattened());
}

pub(super) fn call(cmd: u32, address: u32, size: usize) -> Result<i32, u32> {
    let attr_len = match cmd {
        0 => 48,
        1..=4 | 21 => 32,
        22 | crate::ebpf_objects::TRACE_ATTACH_SELF => 4,
        5 => 64,
        10 => 76,
        11..=14 => 12,
        15 => 16,
        _ => return Err(EINVAL),
    };
    let mut attr = [0u8; 80];
    read_extensible(address, size, &mut attr[..attr_len])?;
    let mut frame = [0; FRAME];
    let fd = word(&attr, 0);
    header(&mut frame, cmd, fd, 0);
    match cmd {
        crate::ebpf_objects::TRACE_ATTACH_SELF => {
            transport::call_exchange_buffer(LINUX_BPF, &mut frame, HEADER)?;
            Ok(0)
        }
        0 => {
            if word(&attr, 16) != 0 || attr[20..28].iter().chain(&attr[44..48]).any(|&v| v != 0) {
                return Err(EOPNOTSUPP);
            }
            frame[HEADER..HEADER + 16].copy_from_slice(&attr[..16]);
            frame[HEADER + 16..HEADER + 32].copy_from_slice(&attr[28..44]);
            transport::call_exchange_buffer(LINUX_BPF, &mut frame, HEADER + 32).map(|v| v as i32)
        }
        22 => transport::call_exchange_buffer(LINUX_BPF, &mut frame, HEADER).map(|_| 0),
        1..=4 | 21 => {
            header(&mut frame, 0xffff, fd, 0);
            let sizes = transport::call_exchange_buffer(LINUX_BPF, &mut frame, HEADER)?;
            let (key, value) = (sizes & 0xffff, sizes >> 16);
            if value == 0 || key + value > FRAME - HEADER {
                return Err(EIO);
            }
            let key_ptr = ptr(&attr, 8)?;
            if key == 0 && key_ptr != 0 {
                return Err(EINVAL);
            }
            let key = if cmd == 4 && key_ptr == 0 { 0 } else { key };
            let flags = word(&attr, 24);
            if word(&attr, 28) != 0 || (cmd != 2 && flags != 0) || flags > 2 {
                return Err(EINVAL);
            }
            header(&mut frame, cmd, fd, flags);
            read(key_ptr, &mut frame[HEADER..HEADER + key])?;
            let mut end = HEADER + key;
            if cmd == 2 {
                read(ptr(&attr, 16)?, &mut frame[end..end + value])?;
                end += value;
            }
            let n = transport::call_exchange_buffer(LINUX_BPF, &mut frame, end)?;
            if matches!(cmd, 1 | 4 | 21) {
                if n != if cmd == 4 { sizes & 0xffff } else { value } {
                    return Err(EIO);
                }
                write(ptr(&attr, 16)?, &frame[..n])?;
            }
            Ok(0)
        }
        5 => {
            if !matches!(fd, crate::ebpf_objects::SOCKET_FILTER | crate::ebpf_objects::TRACEPOINT | crate::ebpf_objects::CPU_SAMPLE | crate::ebpf_objects::PROFILE_EVENT) {
                return Err(EINVAL);
            }
            if attr[40..48].iter().any(|&v| v != 0) {
                return Err(EOPNOTSUPP);
            }
            let level = word(&attr, 24);
            let log_size = word(&attr, 28) as usize;
            let log = ptr(&attr, 32)?;
            if level & !7 != 0 || (level != 0 && (log == 0 || log_size == 0)) {
                return Err(EINVAL);
            }
            if level != 0 {
                write(log, &[0])?;
            }
            let license = ptr(&attr, 16)?;
            let mut byte = [0];
            for index in 0..128 {
                read(license.checked_add(index).ok_or(EFAULT)?, &mut byte)?;
                if byte == [0] {
                    break;
                }
                if index == 127 {
                    return Err(E2BIG);
                }
            }
            let len = (word(&attr, 4) as usize).checked_mul(8).ok_or(E2BIG)?;
            let code = frame
                .get_mut(HEADER..)
                .unwrap()
                .get_mut(..len)
                .ok_or(E2BIG)?;
            read(ptr(&attr, 8)?, code)?;
            let loaded = transport::call_exchange_buffer(LINUX_BPF, &mut frame, HEADER + len);
            if level != 0 {
                let message: &[u8] = if fd == crate::ebpf_objects::PROFILE_EVENT {
                    if loaded.is_ok() { b"profile event verified\n" } else { b"profile event rejected\n" }
                } else if fd == crate::ebpf_objects::CPU_SAMPLE {
                    if loaded.is_ok() { b"CPU sample verified\n" } else { b"CPU sample rejected\n" }
                } else if fd == crate::ebpf_objects::TRACEPOINT {
                    if loaded.is_ok() { b"tracepoint verified\n" } else { b"tracepoint rejected\n" }
                } else if loaded.is_ok() {
                    b"socket filter verified\n"
                } else {
                    b"socket filter rejected\n"
                };
                let count = message.len().min(log_size - 1);
                let logged = write(log, &message[..count])
                    .and_then(|()| write(log.checked_add(count as u32).ok_or(EFAULT)?, &[0]));
                if let Err(errno) = logged {
                    if let Ok(fd) = loaded {
                        let _ = crate::close(fd as i32);
                    }
                    return Err(errno);
                }
            }
            loaded.map(|fd| fd as i32)
        }
        11..=14 => {
            if word(&attr, 8) != 0 {
                return Err(EINVAL);
            }
            let result = transport::call_exchange_buffer(LINUX_BPF, &mut frame, HEADER)?;
            if cmd <= 12 {
                write(
                    address.checked_add(4).ok_or(EFAULT)?,
                    &(result as u32).to_le_bytes(),
                )?;
                Ok(0)
            } else {
                Ok(result as i32)
            }
        }
        15 => {
            let capacity = word(&attr, 4) as usize;
            let info = ptr(&attr, 8)?;
            let available = transport::call_exchange_buffer(LINUX_BPF, &mut frame, HEADER)?;
            let length = capacity.min(available);
            write(info, frame.get(..length).ok_or(EIO)?)?;
            write(
                address.checked_add(4).ok_or(EFAULT)?,
                &(length as u32).to_le_bytes(),
            )?;
            Ok(0)
        }
        10 => {
            if attr[64..76].iter().any(|&v| v != 0) {
                return Err(EOPNOTSUPP);
            }
            let context = ptr(&attr, 48)?;
            let context_size = word(&attr, 40) as usize;
            let context_out = ptr(&attr, 56)?;
            let capacity = word(&attr, 44) as usize;
            if (context == 0) != (context_size == 0) || (context_out == 0) != (capacity == 0) {
                return Err(EINVAL);
            }
            let mut skb = [0; 192];
            read_extensible(context, context_size, &mut skb)?;
            let mark = word(&skb, 8);
            if skb[..8].iter().chain(&skb[12..32]).any(|&v| v != 0) {
                return Err(EINVAL);
            }
            // These ranges are reserved/pointer fields in the Linux test context.
            if skb[168..176].iter().chain(&skb[180..184]).any(|&v| v != 0) {
                return Err(EINVAL);
            }
            if word(&skb, 40) > 1 {
                return Err(crate::ENODEV);
            }
            if skb[44..152].iter().any(|&v| v != 0) {
                return Err(EOPNOTSUPP);
            }
            let gso_segs = u16::try_from(word(&skb, 164)).map_err(|_| EINVAL)?;
            // skb_shared_info carries a u16. Linux leaves the original u32 in ctx_out.
            let gso_size = word(&skb, 176) as u16;
            let with_metadata = skb[32..40].iter().any(|&v| v != 0) || gso_segs != 0 || gso_size != 0;
            let operation = if with_metadata { crate::ebpf_objects::TEST_RUN_METADATA } else { cmd };
            header(&mut frame, operation, fd, mark);
            let len = word(&attr, 8) as usize;
            if len < crate::ebpf_objects::TEST_ETHERNET_HEADER {
                return Err(EINVAL);
            }
            let payload_len = (len - crate::ebpf_objects::TEST_ETHERNET_HEADER) as u32;
            let wire_len = word(&skb, 160);
            if wire_len == 0 {
                skb[160..164].copy_from_slice(&payload_len.to_le_bytes());
            } else if !(payload_len..=65536).contains(&wire_len) {
                return Err(EINVAL);
            }
            let input = ptr(&attr, 16)?;
            let data = frame[HEADER..].get_mut(..len).ok_or(E2BIG)?;
            read(input, data)?;
            if with_metadata {
                data[..2].copy_from_slice(&gso_segs.to_le_bytes());
                data[2..4].copy_from_slice(&gso_size.to_le_bytes());
                data[4..12].copy_from_slice(&skb[32..40]);
            }
            let repeat = word(&attr, 32).max(1);
            let start = crate::time::monotonic_micros()?;
            let mut retval = 0;
            for _ in 0..repeat {
                retval =
                    transport::call_exchange_buffer(LINUX_BPF, &mut frame, HEADER + len)? as u32;
            }
            let elapsed = crate::time::monotonic_micros()?.saturating_sub(start);
            let duration =
                (elapsed.saturating_mul(1000) / u64::from(repeat)).min(u64::from(u32::MAX)) as u32;
            let output = ptr(&attr, 24)?;
            let hint = word(&attr, 12) as usize;
            let copied = if hint == 0 { len } else { len.min(hint) };
            if output != 0 {
                frame[HEADER..HEADER + crate::ebpf_objects::TEST_ETHERNET_HEADER].fill(0);
                write(output, &frame[HEADER..HEADER + copied])?;
            }
            write(
                address.checked_add(12).ok_or(EFAULT)?,
                &(len as u32).to_le_bytes(),
            )?;
            write(address.checked_add(4).ok_or(EFAULT)?, &retval.to_le_bytes())?;
            if size >= 40 {
                write(
                    address.checked_add(36).ok_or(EFAULT)?,
                    &duration.to_le_bytes(),
                )?;
            }
            if copied < len {
                return Err(crate::ENOSPC);
            }
            if context_out != 0 {
                // TEST_RUN uses loopback. wire_len is recorded after Ethernet demultiplexing.
                skb[40..44].copy_from_slice(&1u32.to_le_bytes());
                write(context_out, &skb[..capacity.min(skb.len())])?;
                write(address.checked_add(44).ok_or(EFAULT)?, &(skb.len() as u32).to_le_bytes())?;
                if capacity < skb.len() {
                    return Err(crate::ENOSPC);
                }
            }
            Ok(0)
        }
        _ => Err(EINVAL),
    }
}
