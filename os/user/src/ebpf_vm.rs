//! Socket-filter bytecode. Guest values are never converted to native pointers.
use crate::allocator::Buffer;

#[derive(Clone, Copy)]
struct Insn {
    op: u8,
    dst: usize,
    src: usize,
    off: i16,
    imm: i32,
}
impl Insn {
    fn at(code: &[u8], pc: usize) -> Option<Self> {
        let start = pc.checked_mul(8)?;
        let b = code.get(start..)?.get(..8)?;
        Some(Self {
            op: b[0],
            dst: usize::from(b[1] & 15),
            src: usize::from(b[1] >> 4),
            off: i16::from_le_bytes([b[2], b[3]]),
            imm: i32::from_le_bytes(b[4..8].try_into().ok()?),
        })
    }
    fn width(self) -> usize {
        [4, 2, 1, 8][usize::from((self.op >> 3) & 3)]
    }
    fn target(self, pc: usize) -> Option<usize> {
        let delta = if self.op == 0x06 {
            self.imm
        } else {
            i32::from(self.off)
        };
        (pc + 1).checked_add_signed(delta as isize)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reg {
    Unknown,
    Scalar,
    Known(u32),
    Context,
    Frame(i16),
    Map(u32),
    Value(u32),
    Nullable(u32),
}
impl Reg {
    fn is_scalar(self) -> bool {
        matches!(self, Self::Scalar | Self::Known(_))
    }
}
#[derive(Clone, Copy)]
struct State {
    regs: [Reg; 11],
    stack: [u64; 8],
}
fn stack_range(off: i16, width: usize) -> Option<core::ops::Range<usize>> {
    let pos = usize::try_from(512i32 + i32::from(off)).ok()?;
    let end = pos.checked_add(width)?;
    (end <= 512).then_some(pos..end)
}
fn initialized(s: &State, reg: Reg, len: usize) -> bool {
    let Reg::Frame(off) = reg else {
        return false;
    };
    stack_range(off, len).is_some_and(|range| {
        range
            .into_iter()
            .all(|i| s.stack[i / 64] & (1u64 << (i % 64)) != 0)
    })
}
fn merge(slot: &mut Option<State>, incoming: State) {
    if let Some(old) = slot {
        for (reg, new) in old.regs.iter_mut().zip(incoming.regs) {
            if *reg != new {
                *reg = if reg.is_scalar() && new.is_scalar() {
                    Reg::Scalar
                } else {
                    Reg::Unknown
                };
            }
        }
        for (word, new) in old.stack.iter_mut().zip(incoming.stack) {
            *word &= new;
        }
    } else {
        *slot = Some(incoming);
    }
}

/// Host-side view of the BPF map file descriptors a program may reference.
pub(crate) trait Maps {
    fn sizes(&self, id: u32) -> Option<(usize, usize)>;
    fn lookup(&self, id: u32, key: &[u8]) -> Option<&[u8]>;
    fn lookup_mut(&mut self, id: u32, key: &[u8]) -> Option<&mut [u8]>;
    fn update(&mut self, id: u32, key: &[u8], value: &[u8], flags: u64) -> Result<(), u32>;
    fn read_sequence(&mut self, id: u32, dst: &mut [u8], pop: bool) -> Result<(), u32>;
    fn delete(&mut self, id: u32, key: &[u8]) -> Result<(), u32>;
}

/// Marker for the no-map entry points, which reject every map pseudo reference.
#[cfg(test)]
struct NoMaps;
#[cfg(test)]
impl Maps for NoMaps {
    fn sizes(&self, _: u32) -> Option<(usize, usize)> {
        None
    }
    fn lookup(&self, _: u32, _: &[u8]) -> Option<&[u8]> {
        None
    }
    fn lookup_mut(&mut self, _: u32, _: &[u8]) -> Option<&mut [u8]> {
        None
    }
    fn update(&mut self, _: u32, _: &[u8], _: &[u8], _: u64) -> Result<(), u32> {
        Err(1)
    }
    fn read_sequence(&mut self, _: u32, _: &mut [u8], _: bool) -> Result<(), u32> {
        Err(crate::EINVAL)
    }
    fn delete(&mut self, _: u32, _: &[u8]) -> Result<(), u32> {
        Err(1)
    }
}

#[cfg(test)]
pub fn validate(program: &[u8]) -> bool {
    validate_with_maps(program, &NoMaps)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ContextKind {
    Packet,
    OsEvent,
    ProfileEvent,
}

pub(crate) fn validate_with_maps(program: &[u8], maps: &impl Maps) -> bool {
    validate_for(program, ContextKind::Packet, maps)
}

/// Accepts bytecode that reads only the read-only OS event context (PID, TID, operation).
pub(crate) fn validate_trace_with_maps(program: &[u8], maps: &impl Maps) -> bool {
    validate_for(program, ContextKind::OsEvent, maps)
}

pub(crate) fn validate_profile_with_maps(program: &[u8], maps: &impl Maps) -> bool {
    validate_for(program, ContextKind::ProfileEvent, maps)
}

fn validate_for(program: &[u8], context: ContextKind, maps: &impl Maps) -> bool {
    use Reg::*;
    let n = program.len() / 8;
    if n == 0 || n > 4096 || program.len() % 8 != 0 {
        return false;
    }
    let mut states = Buffer::new();
    if states.resize(n, None).is_err() {
        return false;
    }
    let mut entry = State {
        regs: [Unknown; 11],
        stack: [0; 8],
    };
    entry.regs[1] = Context;
    entry.regs[10] = Frame(0);
    states[0] = Some(entry);
    let mut pc = 0;
    while pc < n {
        let Some(mut s) = states[pc] else {
            return false;
        };
        let i = Insn::at(program, pc).unwrap();
        let (d, r) = (i.dst, i.src);
        if d > 10 || r > 10 {
            return false;
        }
        let regsrc = i.op & 8 != 0;
        let op = i.op >> 4;
        let class = i.op & 7;
        let mut next = pc + 1;
        match i.op {
            0x95 if d == 0 && r == 0 && i.off == 0 && i.imm == 0 && s.regs[0].is_scalar() => {
                pc += 1;
                continue;
            }
            0x18 if d < 10 && r <= 1 && i.off == 0 => {
                let Some(upper) = Insn::at(program, next) else {
                    return false;
                };
                if upper.op != 0
                    || upper.off != 0
                    || upper.dst != 0
                    || upper.src != 0
                    || states[next].is_some()
                {
                    return false;
                }
                s.regs[d] = if r == 0 {
                    if upper.imm == 0 {
                        Known(i.imm as u32)
                    } else {
                        Scalar
                    }
                } else {
                    if upper.imm != 0 || maps.sizes(i.imm as u32).is_none() {
                        return false;
                    }
                    Map(i.imm as u32)
                };
                next += 1;
            }
            0x20 | 0x28 | 0x30 | 0x40 | 0x48 | 0x50 if d == 0 && i.off == 0 => {
                if context != ContextKind::Packet || s.regs[6] != Context
                    || (i.op & 0x40 != 0 && !s.regs[r].is_scalar())
                    || (i.op & 0x40 == 0 && r != 0)
                {
                    return false;
                }
                s.regs[0] = Scalar;
                s.regs[1..6].fill(Unknown);
            }
            0x85 if d == 0 && r == 0 && i.off == 0 && i.imm == 26 => {
                if context != ContextKind::Packet {
                    return false;
                }
                let Known(len) = s.regs[4] else { return false };
                if len == 0 || s.regs[1] != Context || !s.regs[2].is_scalar() {
                    return false;
                }
                match s.regs[3] {
                    Frame(off) => {
                        let Some(range) = stack_range(off, len as usize) else {
                            return false;
                        };
                        for byte in range {
                            s.stack[byte / 64] |= 1u64 << (byte % 64);
                        }
                    }
                    Value(id) if maps.sizes(id).is_some_and(|(_, size)| len as usize <= size) => {}
                    _ => return false,
                }
                s.regs[0] = Scalar;
                s.regs[1..6].fill(Unknown);
            }
            0x85 if d == 0 && r == 0 && i.off == 0 && matches!(i.imm, 87..=89) => {
                let Map(id) = s.regs[1] else {
                    return false;
                };
                let Some((0, value)) = maps.sizes(id) else {
                    return false;
                };
                let Frame(off) = s.regs[2] else {
                    return false;
                };
                let Some(range) = stack_range(off, value) else {
                    return false;
                };
                if i.imm == 87 {
                    if !s.regs[3].is_scalar() || !initialized(&s, Frame(off), value) {
                        return false;
                    }
                } else {
                    for byte in range {
                        s.stack[byte / 64] |= 1u64 << (byte % 64);
                    }
                }
                s.regs[0] = Scalar;
                s.regs[1..6].fill(Unknown);
            }
            0x85 if d == 0 && r == 0 && i.off == 0 && matches!(i.imm, 1..=3) => {
                let Map(id) = s.regs[1] else {
                    return false;
                };
                let Some((key, value)) = maps.sizes(id) else {
                    return false;
                };
                if key == 0
                    || !initialized(&s, s.regs[2], key)
                    || (i.imm == 2
                        && (!initialized(&s, s.regs[3], value) || !s.regs[4].is_scalar()))
                {
                    return false;
                }
                for reg in &mut s.regs {
                    if matches!(reg, Nullable(_) | Value(_)) {
                        *reg = Unknown;
                    }
                }
                s.regs[1..6].fill(Unknown);
                s.regs[0] = if i.imm == 1 { Nullable(id) } else { Scalar };
            }
            0xbc | 0xbf if i.off != 0 => {
                if d == 10
                    || i.imm != 0
                    || !s.regs[r].is_scalar()
                    || !(matches!(i.off, 8 | 16) || (class == 7 && i.off == 32))
                {
                    return false;
                }
                s.regs[d] = Scalar;
            }
            0xd4 | 0xdc | 0xd7 => {
                if !s.regs[d].is_scalar() || r != 0 || i.off != 0 || !matches!(i.imm, 16 | 32 | 64)
                {
                    return false;
                }
                s.regs[d] = Scalar;
            }
            _ if class == 4 || class == 7 => {
                if d == 10 || (i.off != 0 && !(i.off == 1 && matches!(op, 3 | 9))) || op > 12 {
                    return false;
                }
                if (regsrc && i.imm != 0) || (!regsrc && r != 0) {
                    return false;
                }
                if op == 11 {
                    let ty = if regsrc {
                        s.regs[r]
                    } else if class == 4 || i.imm >= 0 {
                        Known(i.imm as u32)
                    } else {
                        Scalar
                    };
                    if ty == Unknown || (class == 4 && !ty.is_scalar()) {
                        return false;
                    }
                    s.regs[d] = ty;
                } else if let Frame(off) = s.regs[d] {
                    if i.op != 0x07 {
                        return false;
                    }
                    let Some(delta) = i32::from(off).checked_add(i.imm) else {
                        return false;
                    };
                    if !(-512..=0).contains(&delta) {
                        return false;
                    }
                    s.regs[d] = Frame(delta as i16);
                } else {
                    if !s.regs[d].is_scalar() || (regsrc && !s.regs[r].is_scalar()) {
                        return false;
                    }
                    if op == 8 && (regsrc || i.imm != 0) {
                        return false;
                    }
                    if !regsrc
                        && (matches!(op, 3 | 9) && i.imm == 0
                            || matches!(op, 6 | 7 | 12)
                                && !(0..if class == 4 { 32 } else { 64 }).contains(&i.imm))
                    {
                        return false;
                    }
                    s.regs[d] = Scalar;
                }
            }
            0xc3 | 0xdb => {
                let width = i.width();
                if !matches!(
                    i.imm,
                    0x00 | 0x01 | 0x40 | 0x41 | 0x50 | 0x51 | 0xa0 | 0xa1 | 0xe1 | 0xf1
                ) || !s.regs[r].is_scalar()
                    || (i.imm == 0xf1 && !s.regs[0].is_scalar())
                {
                    return false;
                }
                match s.regs[d] {
                    Value(id) => {
                        let Some((_, size)) = maps.sizes(id) else {
                            return false;
                        };
                        if i.off < 0 || i.off as usize % width != 0 || i.off as usize + width > size
                        {
                            return false;
                        }
                    }
                    Frame(off) => {
                        let Some(pos) = off.checked_add(i.off) else {
                            return false;
                        };
                        if pos % width as i16 != 0 || !initialized(&s, Frame(pos), width) {
                            return false;
                        }
                    }
                    _ => return false,
                }
                if i.imm == 0xf1 {
                    s.regs[0] = Scalar;
                } else if i.imm & 1 != 0 {
                    s.regs[r] = Scalar;
                }
            }
            _ if (matches!(class, 1 | 2 | 3) && i.op & 0xe0 == 0x60)
                || matches!(i.op, 0x81 | 0x89 | 0x91) =>
            {
                if class == 1 && d == 10 || class != 2 && i.imm != 0 || class == 2 && r != 0 {
                    return false;
                }
                let base = if class == 1 { s.regs[r] } else { s.regs[d] };
                if base == Context {
                    let allowed = match context {
                        ContextKind::Packet => i.width() <= 4 && matches!(i.off & !3, 0 | 8 | 16 | 32 | 36 | 40 | 164 | 176),
                        ContextKind::OsEvent => i.width() <= 4 && matches!(i.off & !3, 0 | 4 | 8),
                        ContextKind::ProfileEvent if i.width() == 8 => matches!(i.off, 24 | 32 | 40 | 48),
                        ContextKind::ProfileEvent => (0..56).contains(&i.off),
                    };
                    if class != 1 || i.off % i.width() as i16 != 0 || !allowed {
                        return false;
                    }
                    s.regs[d] = Scalar;
                } else if let Value(id) = base {
                    let Some((_, size)) = maps.sizes(id) else {
                        return false;
                    };
                    if i.off < 0
                        || i.off as usize + i.width() > size
                        || class == 3 && !s.regs[r].is_scalar()
                    {
                        return false;
                    }
                    if class == 1 {
                        s.regs[d] = Scalar;
                    }
                } else {
                    let Frame(off) = base else {
                        return false;
                    };
                    if class == 3 && !s.regs[r].is_scalar() {
                        return false;
                    }
                    let Some(range) = off
                        .checked_add(i.off)
                        .and_then(|off| stack_range(off, i.width()))
                    else {
                        return false;
                    };
                    for byte in range {
                        let bit = 1u64 << (byte % 64);
                        if class == 1 {
                            if s.stack[byte / 64] & bit == 0 {
                                return false;
                            }
                        } else {
                            s.stack[byte / 64] |= bit;
                        }
                    }
                    if class == 1 {
                        s.regs[d] = Scalar;
                    }
                }
            }
            _ if class == 5 || class == 6 => {
                let Some(t) = i.target(pc) else {
                    return false;
                };
                if t <= pc || t >= n {
                    return false;
                }
                if op == 0 {
                    let encoding_ok = match i.op {
                        0x05 => i.imm == 0,
                        0x06 => i.off == 0,
                        _ => false,
                    };
                    if !encoding_ok || r != 0 || d != 0 {
                        return false;
                    }
                    merge(&mut states[t], s);
                    pc += 1;
                    continue;
                }
                if let Nullable(id) = s.regs[d] {
                    if !matches!(i.op, 0x15 | 0x55) || r != 0 || i.imm != 0 {
                        return false;
                    }
                    let mut taken = s;
                    taken.regs[d] = if op == 1 { Scalar } else { Value(id) };
                    s.regs[d] = if op == 1 { Value(id) } else { Scalar };
                    merge(&mut states[t], taken);
                    if next >= n {
                        return false;
                    }
                    merge(&mut states[next], s);
                    pc = next;
                    continue;
                }
                if !matches!(op,1..=7|10..=13)
                    || !s.regs[d].is_scalar()
                    || (regsrc && (!s.regs[r].is_scalar() || i.imm != 0))
                    || (!regsrc && r != 0)
                {
                    return false;
                }
                merge(&mut states[t], s);
            }
            _ => return false,
        }
        if next >= n {
            return false;
        }
        merge(&mut states[next], s);
        pc = next;
    }
    true
}

fn sign_extend(value: u64, bits: u32) -> u64 {
    let shift = 64 - bits;
    (((value << shift) as i64) >> shift) as u64
}

fn alu(op: u8, offset: i16, a: u64, b: u64, bits: u32) -> Option<u64> {
    let shift = (b as u32) & (bits - 1);
    let mask = if bits == 32 {
        u32::MAX as u64
    } else {
        u64::MAX
    };
    let (a, b) = (a & mask, b & mask);
    if offset == 1 {
        let dividend = sign_extend(a, bits) as i64;
        let divisor = sign_extend(b, bits) as i64;
        let result = match (op, divisor) {
            (3, 0) => 0,
            (9, 0) => dividend,
            (3, _) => dividend.wrapping_div(divisor),
            (9, _) => dividend.wrapping_rem(divisor),
            _ => return None,
        };
        return Some(result as u64 & mask);
    }
    Some(
        mask & match op {
            0 => a.wrapping_add(b),
            1 => a.wrapping_sub(b),
            2 => a.wrapping_mul(b),
            3 => a.checked_div(b).unwrap_or(0),
            4 => a | b,
            5 => a & b,
            6 => a << shift,
            7 => a >> shift,
            8 => a.wrapping_neg(),
            9 => a.checked_rem(b).unwrap_or(a),
            10 => a ^ b,
            11 => b,
            12 if bits == 32 => ((a as i32) >> shift) as u64,
            12 => ((a as i64) >> shift) as u64,
            _ => return None,
        },
    )
}

#[cfg(test)]
pub fn execute(program: &[u8], packet: &[u8]) -> Option<u32> {
    execute_with_maps(program, packet, &mut NoMaps)
}

#[cfg(test)]
pub fn execute_with_maps(program: &[u8], packet: &[u8], maps: &mut impl Maps) -> Option<u32> {
    if !validate_with_maps(program, maps) {
        return None;
    }
    execute_verified(program, packet, PacketMetadata::default(), maps)
}

#[derive(Clone, Copy, Default)]
pub(crate) struct PacketMetadata {
    pub mark: u32,
    pub priority: u32,
    pub ingress_ifindex: u32,
    pub ifindex: u32,
    pub protocol_be: u16,
    pub gso_segs: u16,
    pub gso_size: u16,
}

/// Runs immutable bytecode previously accepted against the same pinned maps.
pub(crate) fn execute_verified(
    program: &[u8],
    packet: &[u8],
    metadata: PacketMetadata,
    maps: &mut impl Maps,
) -> Option<u32> {
    execute_for(program, ContextKind::Packet, packet, metadata, maps, &[])
}

/// Runs bytecode accepted by `validate_trace_with_maps` against the same pinned maps.
pub(crate) fn execute_trace_verified(
    program: &[u8],
    pid: u32,
    tid: u32,
    operation: u32,
    maps: &mut impl Maps,
) -> Option<u32> {
    execute_for(program, ContextKind::OsEvent, &[], PacketMetadata::default(), maps, &[pid, tid, operation])
}

/// Architecture-specific read-only bpfprof context. Its first three words
/// mirror CPU_SAMPLE; only four aligned duration fields allow 64-bit loads.
pub(crate) fn execute_profile_verified(
    program: &[u8], sample: &dcpu32_os_abi::profile::Sample, maps: &mut impl Maps,
) -> Option<u32> {
    let operation = crate::protocol::profile_operation(sample);
    let [sl, sh] = sample.system_us;
    let [il, ih] = sample.ipc_us;
    let [rl, rh] = sample.ready_us;
    let [bl, bh] = sample.blocked_us;
    let words = [sample.pid, sample.tid, sample.pc, sample.event, operation, sample.user_us,
                 sl, sh, il, ih, rl, rh, bl, bh];
    execute_for(program, ContextKind::ProfileEvent, &[], PacketMetadata::default(), maps, &words)
}

fn execute_for(
    program: &[u8],
    context: ContextKind,
    packet: &[u8],
    metadata: PacketMetadata,
    maps: &mut impl Maps,
    event: &[u32],
) -> Option<u32> {
    let mut regs = [0u64; 11];
    // Distinct virtual addresses let MOV64 preserve the kind of the base.
    regs[1] = 1u64 << 32;
    regs[10] = 512;
    let mut stack = [0u8; 512];
    const VALUE: u64 = 2u64 << 32;
    let mut result_key = [0u8; 512];
    let mut result_id = None;
    let mut pc = 0;
    loop {
        let i = Insn::at(program, pc)?;
        let (d, r) = (i.dst, i.src);
        let class = i.op & 7;
        let op = i.op >> 4;
        let mut b = if i.op & 8 != 0 {
            regs[r]
        } else {
            i.imm as i64 as u64
        };
        match i.op {
            0x95 => return Some(regs[0] as u32),
            0x18 => {
                pc += 1;
                let upper = Insn::at(program, pc)?.imm;
                regs[d] = if upper == 0 {
                    i.imm as u32 as u64
                } else {
                    (i.imm as u32 as u64) | ((upper as u32 as u64) << 32)
                };
            }
            0x20 | 0x28 | 0x30 | 0x40 | 0x48 | 0x50 => {
                if context != ContextKind::Packet {
                    return None;
                }
                let offset = i64::from(i.imm)
                    + if i.op & 0x40 != 0 {
                        i64::from(regs[r] as u32)
                    } else {
                        0
                    };
                let data = usize::try_from(offset)
                    .ok()
                    .and_then(|off| packet.get(off..))
                    .and_then(|s| s.get(..i.width()));
                let Some(data) = data else {
                    return Some(0);
                };
                regs[0] = data.iter().fold(0, |v, &byte| (v << 8) | u64::from(byte));
            }
            0x85 if i.imm == 26 => {
                if context != ContextKind::Packet {
                    return None;
                }
                let offset = regs[2] as u32;
                let len = regs[4] as usize;
                let dest = if regs[3] == VALUE {
                    let (id, n) = result_id?;
                    maps.lookup_mut(id, &result_key[..n])?
                } else {
                    stack.get_mut(regs[3] as usize..)?
                }
                .get_mut(..len)?;
                let data = packet
                    .get(offset as usize..)
                    .and_then(|bytes| bytes.get(..len));
                regs[0] = match data {
                    Some(bytes) if offset <= i32::MAX as u32 => {
                        dest.copy_from_slice(bytes);
                        0
                    }
                    _ => {
                        dest.fill(0);
                        (-i64::from(crate::EFAULT)) as u64
                    }
                };
            }
            0x85 if matches!(i.imm, 87..=89) => {
                let id = regs[1] as u32;
                let (0, size) = maps.sizes(id)? else {
                    return None;
                };
                let value = stack.get_mut(regs[2] as usize..)?.get_mut(..size)?;
                let result = if i.imm == 87 {
                    maps.update(id, &[], value, regs[3])
                } else {
                    maps.read_sequence(id, value, i.imm == 88)
                };
                regs[0] = result.err().map_or(0, |errno| (-i64::from(errno)) as u64);
            }
            0x85 => {
                let id = regs[1] as u32;
                let (key_size, value_size) = maps.sizes(id)?;
                let key = stack.get(regs[2] as usize..)?.get(..key_size)?;
                result_id = None;
                regs[0] = match i.imm {
                    1 => {
                        if maps.lookup(id, key).is_some() {
                            result_key[..key_size].copy_from_slice(key);
                            result_id = Some((id, key_size));
                            VALUE
                        } else {
                            0
                        }
                    }
                    2 | 3 => {
                        let res = if i.imm == 2 {
                            let value = stack.get(regs[3] as usize..)?.get(..value_size)?;
                            maps.update(id, key, value, regs[4])
                        } else {
                            maps.delete(id, key)
                        };
                        res.err().map_or(0, |errno| (-i64::from(errno)) as u64)
                    }
                    _ => return None,
                };
            }
            0xbc | 0xbf if i.off != 0 => {
                let extended = sign_extend(regs[r], i.off as u32);
                regs[d] = if class == 4 {
                    extended as u32 as u64
                } else {
                    extended
                };
            }
            0xd4 | 0xdc | 0xd7 => {
                let swap = i.op != 0xd4; // The guest uses little-endian byte order.
                let v = regs[d];
                regs[d] = match (i.imm, swap) {
                    (16, true) => (v as u16).swap_bytes() as u64,
                    (16, false) => v as u16 as u64,
                    (32, true) => (v as u32).swap_bytes() as u64,
                    (32, false) => v as u32 as u64,
                    (64, true) => v.swap_bytes(),
                    (64, false) => v,
                    _ => return None,
                };
            }
            _ if class == 4 || class == 7 => {
                regs[d] = alu(op, i.off, regs[d], b, if class == 4 { 32 } else { 64 })?
            }
            0xc3 | 0xdb => {
                let width = i.width();
                // The broker owns map storage exclusively throughout execution.
                let cell = if regs[d] == VALUE {
                    let (id, n) = result_id?;
                    maps.lookup_mut(id, &result_key[..n])?
                        .get_mut(i.off as usize..)?
                        .get_mut(..width)?
                } else {
                    let pos = (regs[d] as usize).checked_add_signed(i.off as isize)?;
                    stack.get_mut(pos..)?.get_mut(..width)?
                };
                let mut bytes = [0; 8];
                bytes[..width].copy_from_slice(cell);
                let old = u64::from_le_bytes(bytes);
                let operand = regs[r];
                let expected = if width == 4 {
                    regs[0] as u32 as u64
                } else {
                    regs[0]
                };
                let new = match i.imm & !1 {
                    0 => old.wrapping_add(operand),
                    0x40 => old | operand,
                    0x50 => old & operand,
                    0xa0 => old ^ operand,
                    0xe0 => operand,
                    0xf0 if old == expected => operand,
                    0xf0 => old,
                    _ => return None,
                };
                cell.copy_from_slice(&new.to_le_bytes()[..width]);
                if i.imm == 0xf1 {
                    regs[0] = old;
                } else if i.imm & 1 != 0 {
                    regs[r] = old;
                }
            }
            _ if matches!(class, 1 | 2 | 3) => {
                let base = if class == 1 { regs[r] } else { regs[d] };
                if class == 1 && base == 1u64 << 32 {
                    if context == ContextKind::ProfileEvent && i.width() == 8 {
                        let index = usize::try_from(i.off).ok()? / 4;
                        regs[d] = u64::from(*event.get(index)?) | u64::from(*event.get(index + 1)?) << 32;
                        pc += 1;
                        continue;
                    }
                    let (word, native_width) = match (context, i.off & !3) {
                        (ContextKind::OsEvent | ContextKind::ProfileEvent, off) => (*event.get(usize::try_from(off).ok()? / 4)?, 4),
                        (ContextKind::Packet, 0) => (packet.len() as u32, 4),
                        (ContextKind::Packet, 8) => (metadata.mark, 4),
                        (ContextKind::Packet, 16) => (u32::from(metadata.protocol_be), 2),
                        (ContextKind::Packet, 32) => (metadata.priority, 4),
                        (ContextKind::Packet, 36) => (metadata.ingress_ifindex, 4),
                        (ContextKind::Packet, 40) => (metadata.ifindex, 4),
                        (ContextKind::Packet, 164) => (u32::from(metadata.gso_segs), 2),
                        (ContextKind::Packet, 176) => (u32::from(metadata.gso_size), 2),
                        _ => return None,
                    };
                    // Linux extracts a subfield only for loads narrower than its backing field.
                    let value = if i.width() < native_width {
                        let shift = (i.off & 3) * 8;
                        (word >> shift) & ((1 << (i.width() * 8)) - 1)
                    } else {
                        word
                    };
                    regs[d] = u64::from(value);
                } else if base == VALUE {
                    let (id, n) = result_id?;
                    let key = &result_key[..n];
                    let range = i.off as usize..i.off as usize + i.width();
                    if class == 1 {
                        let mut word = [0; 8];
                        word[..i.width()].copy_from_slice(maps.lookup(id, key)?.get(range)?);
                        regs[d] = u64::from_le_bytes(word);
                    } else {
                        let v = if class == 2 {
                            i.imm as i64 as u64
                        } else {
                            regs[r]
                        };
                        maps.lookup_mut(id, key)?
                            .get_mut(range)?
                            .copy_from_slice(&v.to_le_bytes()[..i.width()]);
                    }
                } else {
                    let pos = (base as usize).checked_add_signed(i.off as isize)?;
                    let range = pos..pos.checked_add(i.width())?;
                    if class == 1 {
                        let mut bytes = [0; 8];
                        bytes[..i.width()].copy_from_slice(stack.get(range)?);
                        regs[d] = u64::from_le_bytes(bytes);
                    } else {
                        let v = if class == 2 {
                            i.imm as i64 as u64
                        } else {
                            regs[r]
                        };
                        stack
                            .get_mut(range)?
                            .copy_from_slice(&v.to_le_bytes()[..i.width()]);
                    }
                }
                if i.op & 0xe0 == 0x80 {
                    regs[d] = sign_extend(regs[d], (i.width() * 8) as u32);
                }
            }
            _ => {
                let mut a = regs[d];
                if class == 6 {
                    a = a as u32 as u64;
                    b = b as u32 as u64;
                }
                let signed = |v: u64| {
                    if class == 6 {
                        v as i32 as i64
                    } else {
                        v as i64
                    }
                };
                let jump = match op {
                    0 => true,
                    1 => a == b,
                    2 => a > b,
                    3 => a >= b,
                    4 => a & b != 0,
                    5 => a != b,
                    6 => signed(a) > signed(b),
                    7 => signed(a) >= signed(b),
                    10 => a < b,
                    11 => a <= b,
                    12 => signed(a) < signed(b),
                    13 => signed(a) <= signed(b),
                    _ => return None,
                };
                if jump {
                    pc = i.target(pc)?;
                    continue;
                }
            }
        }
        pc += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate alloc;
    use alloc::vec::Vec;
    fn program(insns: &[(u8, u8, i16, i32)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for &(op, regs, off, imm) in insns {
            bytes.extend_from_slice(&[op, regs]);
            bytes.extend_from_slice(&off.to_le_bytes());
            bytes.extend_from_slice(&imm.to_le_bytes());
        }
        bytes
    }
    const EXIT: (u8, u8, i16, i32) = (0x95, 0, 0, 0);
    #[test]
    fn atomic_width_operations_and_return_registers() {
        for (opcode, load) in [(0xc3, 0x61), (0xdb, 0x79)] {
            for (operation, expected) in [(0, 13), (0x40, 11), (0x50, 2), (0xa0, 9), (0xe0, 3)] {
                for fetch in [0, 1] {
                    if operation == 0xe0 && fetch == 0 {
                        continue;
                    }
                    let prefix = [
                        (0x7a, 10, -8, 10),
                        (0xb7, 1, 0, 3),
                        (opcode, 0x1a, -8, operation | fetch),
                    ];
                    for (last, want) in [
                        ((load, 0xa0, -8, 0), expected),
                        ((0xbf, 0x10, 0, 0), if fetch == 0 { 3 } else { 10 }),
                    ] {
                        let mut insns = prefix.to_vec();
                        insns.extend([last, EXIT]);
                        assert_eq!(execute(&program(&insns), &[]), Some(want));
                    }
                }
            }
            for (expected, after) in [(9, 10), (10, 3)] {
                let mut insns = alloc::vec![
                    (0x7a, 10, -8, 10),
                    (0xb7, 1, 0, 3),
                    (0xb7, 0, 0, expected),
                    (opcode, 0x1a, -8, 0xf1),
                    EXIT
                ];
                assert_eq!(execute(&program(&insns), &[]), Some(10));
                insns.insert(4, (load, 0xa0, -8, 0));
                assert_eq!(execute(&program(&insns), &[]), Some(after));
            }
        }
        for (offset, code) in [(-7, 0xc3), (-16, 0xdb), (-8, 0xd3)] {
            assert!(!validate(&program(&[
                (0x7a, 10, -8, 0),
                (0xb7, 0, 0, 1),
                (code, 10, offset, 1),
                EXIT
            ])));
        }
    }
    #[test]
    fn word_fetch_zero_extends_and_double_word_carries() {
        for (opcode, expected_high) in [(0xc3, 0), (0xdb, u32::MAX)] {
            let code = program(&[
                (0x7a, 10, -8, -1),
                (0xb7, 1, 0, 1),
                (opcode, 0x1a, -8, 1),
                (0xbf, 0x10, 0, 0),
                (0x77, 0, 0, 32),
                EXIT,
            ]);
            assert_eq!(execute(&code, &[]), Some(expected_high));
        }
        let code = program(&[
            (0x7a, 10, -8, 0),
            (0x62, 10, -8, -1),
            (0xb7, 1, 0, 1),
            (0xdb, 0x1a, -8, 0),
            (0x61, 0xa0, -4, 0),
            EXIT,
        ]);
        assert_eq!(execute(&code, &[]), Some(1));
    }

    #[test]
    fn socket_header_load_returns_wire_order_or_drops_short_packet() {
        let code = program(&[(0xbf, 0x16, 0, 0), (0x28, 0, 0, 2), EXIT]);
        assert_eq!(execute(&code, &[0, 0, 0x86, 0xdd]), Some(0x86dd));
        assert_eq!(execute(&code, &[0, 0, 0x86]), Some(0));
    }
    #[test]
    fn skb_load_bytes_copies_or_clears_the_entire_destination() {
        let mut insns = [
            (0xb7, 2, 0, 1),
            (0xbf, 0xa3, 0, 0),
            (0x07, 3, 0, -4),
            (0xb7, 4, 0, 4),
            (0x62, 10, -4, -1),
            (0x85, 0, 0, 26),
            (0x61, 0xa0, -4, 0),
            EXIT,
        ];
        assert_eq!(
            execute(&program(&insns), &[0, 1, 2, 3, 4]),
            Some(0x04030201)
        );
        assert_eq!(execute(&program(&insns), &[0, 1, 2, 3]), Some(0));
        insns[6] = (0xbf, 0, 0, 0);
        assert_eq!(
            execute(&program(&insns), &[0, 1, 2, 3]),
            Some(0u32.wrapping_sub(crate::EFAULT))
        );
        for len in [0, 5, -1] {
            insns[3].3 = len;
            assert!(!validate(&program(&insns)));
        }
        insns[3] = (0x61, 0x14, 0, 0); // runtime packet length
        assert!(!validate(&program(&insns)));
    }
    #[test]
    fn skb_load_bytes_writes_checked_map_values() {
        use crate::ebpf_objects::{Map as BpfMap, Object};
        let mut maps = [const { None }; crate::descriptors::LINUX_OBJECTS];
        maps[1] = Some(Object::Map(BpfMap::new(2, 4, 4, 1).unwrap()));
        let mut insns = [
            (0xbf, 0x16, 0, 0),
            (0x62, 10, -4, 0),
            (0x18, 0x11, 0, 1),
            (0, 0, 0, 0),
            (0xbf, 0xa2, 0, 0),
            (0x07, 2, 0, -4),
            (0x85, 0, 0, 1),
            (0x15, 0, 5, 0),
            (0xbf, 0x03, 0, 0),
            (0xbf, 0x61, 0, 0),
            (0xb7, 2, 0, 0),
            (0xb7, 4, 0, 4),
            (0x85, 0, 0, 26),
            EXIT,
        ];
        for (packet, result, stored) in [
            (&b"data"[..], 0, *b"data"),
            (&b""[..], 0u32.wrapping_sub(crate::EFAULT), [0; 4]),
        ] {
            assert_eq!(
                execute_with_maps(&program(&insns), packet, &mut maps),
                Some(result)
            );
            assert_eq!(maps.lookup(1, &[0; 4]), Some(&stored[..]));
        }
        insns[11].3 = 5;
        assert!(!validate_with_maps(&program(&insns), &maps));
    }

    #[test]
    fn sequence_helpers_check_map_type_and_initialize_output_on_empty() {
        use crate::ebpf_objects::{Map as BpfMap, Object};
        let mut maps = [const { None }; crate::descriptors::LINUX_OBJECTS];
        maps[1] = Some(Object::Map(BpfMap::new(22, 0, 4, 2).unwrap()));
        let mut insns = [
            (0x18, 0x11, 0, 1),
            (0, 0, 0, 0),
            (0xbf, 0xa2, 0, 0),
            (0x07, 2, 0, -4),
            (0xb7, 3, 0, 0),
            (0x85, 0, 0, 87),
            (0x61, 0xa0, -4, 0),
            EXIT,
        ];
        assert!(!validate_with_maps(&program(&insns), &maps));
        for helper in [88, 89] {
            insns[5].3 = helper;
            assert_eq!(execute_with_maps(&program(&insns), &[], &mut maps), Some(0));
            let mut dirty = insns.to_vec();
            dirty.insert(5, (0x62, 10, -4, -1));
            assert_eq!(execute_with_maps(&program(&dirty), &[], &mut maps), Some(0));
        }
        insns[5].3 = 1;
        assert!(!validate_with_maps(&program(&insns), &maps));
        maps[1] = Some(Object::Map(BpfMap::new(1, 4, 4, 2).unwrap()));
        insns[5].3 = 89;
        assert!(!validate_with_maps(&program(&insns), &maps));
    }

    #[test]
    fn signed_loads_and_moves_respect_source_and_result_width() {
        for (opcode, bits) in [(0x91, 8), (0x89, 16), (0x81, 32)] {
            let sign = 1u32 << (bits - 1);
            for (raw, negative) in [(sign, true), (sign - 1, false)] {
                let load = [
                    (0x62, 10, -4, raw as i32),
                    (opcode, 0xa0, -4, 0),
                    (0x77, 0, 0, 32),
                    EXIT,
                ];
                assert_eq!(
                    execute(&program(&load), &[]),
                    Some(if negative { u32::MAX } else { 0 })
                );
                for mov in [0xbc, 0xbf] {
                    let insns = [
                        (0xb4, 1, 0, raw as i32),
                        (mov, 0x10, bits, 0),
                        (0x77, 0, 0, 32),
                        EXIT,
                    ];
                    let expected = if bits == 32 && mov == 0xbc {
                        None
                    } else {
                        Some(if negative && mov == 0xbf { u32::MAX } else { 0 })
                    };
                    assert_eq!(execute(&program(&insns), &[]), expected);
                }
            }
        }
        for insn in [
            (0x99, 0xa0, -8, 0),
            (0x91, 0xa0, -1, 0),
            (0xbf, 0xa0, 8, 0),
            (0xb7, 0, 8, 0),
        ] {
            assert!(!validate(&program(&[insn, EXIT])));
        }
        let low = [(0xb4, 1, 0, 0x80), (0xbc, 0x10, 8, 0), EXIT];
        assert_eq!(execute(&program(&low), &[]), Some(0xffff_ff80));
    }

    #[test]
    fn signed_load_checks_map_value_extent() {
        use crate::ebpf_objects::{Map as BpfMap, Object};
        let mut maps = [const { None }; crate::descriptors::LINUX_OBJECTS];
        let mut map = BpfMap::new(2, 4, 4, 1).unwrap();
        map.update(&[0; 4], &[0, 0, 0x80, 0xff], 0).unwrap();
        maps[1] = Some(Object::Map(map));
        let mut code = [
            (0x18, 0x11, 0, 1),
            (0, 0, 0, 0),
            (0x62, 10, -4, 0),
            (0xbf, 0xa2, 0, 0),
            (0x07, 2, 0, -4),
            (0x85, 0, 0, 1),
            (0x15, 0, 1, 0),
            (0x89, 0, 2, 0),
            EXIT,
        ];
        assert_eq!(
            execute_with_maps(&program(&code), &[], &mut maps),
            Some(0xffff_ff80)
        );
        code[7].2 = 3;
        assert!(!validate_with_maps(&program(&code), &maps));
    }

    #[test]
    fn signed_division_and_remainder_use_operand_width() {
        for (class, bits) in [(4, 32), (7, 64)] {
            let min = if bits == 32 {
                i32::MIN as i64
            } else {
                i64::MIN
            };
            for (a, b, div, rem) in [
                (-7i64, 3i64, -2i64, -1i64),
                (7, -3, -2, 1),
                (-7, -3, 2, -1),
                (-7, 0, 0, -7),
                (min, -1, min, 0),
            ] {
                for (op, expected) in [(0x30, div), (0x90, rem)] {
                    for regsrc in [false, true] {
                        let mut insns = [
                            (0x18, 0, 0, a as i32),
                            (0, 0, 0, (a >> 32) as i32),
                            (0xb7, 1, 0, b as i32),
                            (
                                op | class | if regsrc { 8 } else { 0 },
                                if regsrc { 0x10 } else { 0 },
                                1,
                                if regsrc { 0 } else { b as i32 },
                            ),
                            (0x77, 0, 0, 0),
                            EXIT,
                        ];
                        if b == 0 && !regsrc {
                            assert!(!validate(&program(&insns)));
                            continue;
                        }
                        assert_eq!(execute(&program(&insns), &[]), Some(expected as u32));
                        insns[4].3 = 32;
                        let high = if bits == 32 {
                            0
                        } else {
                            (expected >> 32) as u32
                        };
                        assert_eq!(execute(&program(&insns), &[]), Some(high));
                    }
                }
            }
        }
        for (op, off) in [(0x37, 2), (0x97, -1), (0x07, 1)] {
            assert!(!validate(&program(&[
                (0xb7, 0, 0, 3),
                (op, 0, off, 1),
                EXIT
            ])));
        }
    }

    #[test]
    fn endian_instructions_clear_bits_above_the_selected_width() {
        let value = 0x0123_4567_89ab_cdefu64;
        for (opcode, swap) in [(0xd4, false), (0xdc, true), (0xd7, true)] {
            for (bits, native, reversed) in [
                (16, 0xcdef, 0xefcd),
                (32, 0x89ab_cdef, 0xefcd_ab89),
                (64, value, 0xefcd_ab89_6745_2301),
            ] {
                let expected = if swap { reversed } else { native };
                for shift in [0, 32] {
                    let insns = [
                        (0x18, 0, 0, value as i32),
                        (0, 0, 0, (value >> 32) as i32),
                        (opcode, 0, 0, bits),
                        (0x77, 0, 0, shift),
                        EXIT,
                    ];
                    assert_eq!(
                        execute(&program(&insns), &[]),
                        Some((expected >> shift) as u32)
                    );
                }
            }
        }
        for insn in [
            (0xdf, 0, 0, 64),
            (0xd7, 0, 0, 8),
            (0xd7, 0, 1, 16),
            (0xd7, 0x10, 0, 16),
            (0xd7, 10, 0, 64),
        ] {
            assert!(!validate(&program(&[(0xb7, 0, 0, 1), insn, EXIT])));
        }
    }

    #[test]
    fn unconditional_jump_uses_the_displacement_of_its_class() {
        let mut code = [
            (0x61, 0x10, 0, 0),
            (0x15, 0, 2, 14),
            (0xb7, 0, 0, 3),
            (0x06, 0, 0, 1),
            (0xb7, 0, 0, 7),
            EXIT,
        ];
        for branch in [(0x06, 0, 0, 1), (0x05, 0, 1, 0)] {
            code[3] = branch;
            assert_eq!(execute(&program(&code), &[0; 14]), Some(7));
            assert_eq!(execute(&program(&code), &[0; 15]), Some(3));
        }
        for branch in [
            (0x06, 0, 1, 1),
            (0x05, 0, 1, 1),
            (0x06, 1, 0, 1),
            (0x06, 0, 0, -1),
            (0x06, 0, 0, i32::MAX),
            (0x06, 0, 0, i32::MIN),
            (0x06, 0, 0, 2),
        ] {
            code[3] = branch;
            assert!(!validate(&program(&code)));
        }
        assert!(!validate(&program(&[
            (0x61, 0x10, 0, 0),
            (0x16, 0, 1, 14),
            (0x06, 0, 0, 1),
            (0x18, 0, 0, 11),
            (0, 0, 0, 0),
            EXIT
        ])));
    }

    #[test]
    fn profiling_context_exposes_typed_read_only_fields_and_full_durations() {
        use dcpu32_os_abi::profile::{PARTIAL, Sample};
        let sample = Sample {
            pid: 7, tid: 9, pc: 0x401000, operation: 0xabcd4006, user_us: 500,
            system_us: [11, 0x11000000], ipc_us: [22, 0x22000000],
            ready_us: [33, 0x33000000], blocked_us: [44, 0x44000000], ..Sample::EMPTY
        };
        for event in [0, 1, 2, 3, 4 | PARTIAL, 2 | PARTIAL] {
            let sample = Sample { event, ..sample };
            for (off, value) in [(0, 7), (4, 9), (8, 0x401000), (12, event),
                (16, if event & !PARTIAL == 2 { 6 } else { sample.operation }), (20, 500)] {
                let code = program(&[(0x61, 0x10, off, 0), EXIT]);
                assert!(validate_profile_with_maps(&code, &NoMaps));
                assert_eq!(execute_profile_verified(&code, &sample, &mut NoMaps), Some(value));
            }
            for (offset, words) in [(24, sample.system_us), (32, sample.ipc_us),
                                    (40, sample.ready_us), (48, sample.blocked_us)] {
                for (shift, expected) in [(0, words[0]), (32, words[1])] {
                    let code = program(&[(0x79, 0x10, offset, 0), (0x77, 0, 0, shift), EXIT]);
                    assert!(validate_profile_with_maps(&code, &NoMaps));
                    assert_eq!(execute_profile_verified(&code, &sample, &mut NoMaps), Some(expected));
                    assert!(!validate_trace_with_maps(&code, &NoMaps));
                }
            }
        }
        for load in [(0x61, 0x10, 56, 0), (0x79, 0x10, 8, 0), (0x79, 0x10, 28, 0),
                     (0x61, 0x10, -4, 0), (0x20, 0, 0, 0)] {
            assert!(!validate_profile_with_maps(&program(&[load, EXIT]), &NoMaps));
        }
        assert!(!validate_profile_with_maps(&program(&[(0xb7, 0, 0, 0), (0x62, 1, 24, 0), EXIT]), &NoMaps));
    }

    #[test]
    fn tracepoint_uses_authenticated_event_fields_and_its_own_access_rules() {
        for (off, expected) in [(0, 7), (4, 3), (8, 100)] {
            let code = program(&[(0x61, 0x10, off, 0), EXIT]);
            assert!(validate_trace_with_maps(&code, &NoMaps));
            assert_eq!(execute_trace_verified(&code, 7, 3, 100, &mut NoMaps), Some(expected));
        }
        for insns in [
            &[(0x61, 0x10, 12, 0), EXIT][..],
            &[(0xb7, 0, 0, 1), (0x62, 1, 0, 0), EXIT],
            &[(0xbf, 0x16, 0, 0), (0x20, 0, 0, 0), EXIT],
        ] {
            assert!(!validate_trace_with_maps(&program(insns), &NoMaps));
        }
        let mut maps = [const { None }; crate::descriptors::LINUX_OBJECTS];
        maps[1] = Some(crate::ebpf_objects::Object::Map(crate::ebpf_objects::Map::new(2, 4, 4, 1).unwrap()));
        let code = program(&[
            (0x61, 0x17, 8, 0), (0x62, 10, -4, 0),
            (0x18, 0x11, 0, 1), (0, 0, 0, 0),
            (0xbf, 0xa2, 0, 0), (0x07, 2, 0, -4), (0x85, 0, 0, 1),
            (0x15, 0, 1, 0), (0xc3, 0x70, 0, 0), (0xb7, 0, 0, 0), EXIT,
        ]);
        assert!(validate_trace_with_maps(&code, &maps));
        for operation in [20, 32] {
            assert_eq!(execute_trace_verified(&code, 7, 3, operation, &mut maps), Some(0));
        }
        assert_eq!(maps.lookup(1, &0u32.to_le_bytes()), Some(&52u32.to_le_bytes()[..]));
    }

    #[test]
    fn context_subfields_follow_load_width_and_alignment() {
        let metadata = PacketMetadata { mark: 0x89ab_cdef, protocol_be: 0xdd86, ..Default::default() };
        for (opcode, offset, expected) in [
            (0x71, 1, 1), (0x69, 0, 0x123), (0x71, 11, 0x89),
            (0x89, 10, 0xffff89ab), (0x91, 8, 0xffffffef), (0x81, 8, 0x89abcdef),
            (0x71, 17, 0xdd), (0x71, 18, 0), (0x69, 18, 0xdd86),
        ] {
            let code = program(&[(opcode, 0x10, offset, 0), EXIT]);
            assert!(validate(&code));
            assert_eq!(execute_verified(&code, &[0; 0x123], metadata, &mut NoMaps), Some(expected));
        }
        for (opcode, regs, offset) in [(0x69, 0x10, 1), (0x61, 0x10, 2),
            (0x79, 0x10, 0), (0x71, 0x10, 4), (0x71, 0x10, -1), (0x72, 1, 8)] {
            assert!(!validate(&program(&[(0xb7, 0, 0, 1), (opcode, regs, offset, 0), EXIT])));
        }
    }
    #[test]
    fn context_length_and_initialized_stack() {
        let code = program(&[
            (0x61, 0x10, 0, 0),
            (0x63, 0x0a, -4, 0),
            (0x61, 0xa0, -4, 0),
            EXIT,
        ]);
        assert_eq!(execute(&code, &[1; 7]), Some(7));
    }
    #[test]
    fn rejects_invalid_control_flow_and_uninitialized_state() {
        for insns in [
            &[EXIT][..],
            &[(0x61, 0xa0, -4, 0), EXIT],
            &[
                (0xb7, 0, 0, 1),
                (0x15, 0, 1, 1),
                (0x62, 10, -4, 1),
                (0x61, 0xa0, -4, 0),
                EXIT,
            ],
            &[
                (0xb7, 0, 0, 1),
                (0x15, 0, 1, 1),
                (0x18, 0, 0, 0),
                (0, 0, 0, 0),
                EXIT,
            ],
            &[(0xb7, 0, 0, 1), (0x05, 0, -1, 0), EXIT],
        ] {
            assert!(!validate(&program(insns)));
        }
    }
}
