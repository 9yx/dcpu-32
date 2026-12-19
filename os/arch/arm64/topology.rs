//! Match the CPU, PSCI, GIC and timer resources as a unit before touching MMIO.
//! The caller supplies the board profile. Never dereference an FDT-provided address.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Board { Virt, Lenovo }

impl Board {
    pub fn affinity(self, cpu: usize) -> u64 {
        match self {
            Self::Virt => cpu as u64,
            Self::Lenovo => ((cpu / 4) * 256 + cpu % 4) as u64,
        }
    }

    /// ICC_SGI1R targets for rescheduling. Both supported boards have
    /// Aff3=Aff2=0 and contiguous clusters of fewer than 16 CPUs.
    pub fn reschedule_targets(self, sender: usize, active: u8, requested: u8, mut send: impl FnMut(u64)) {
        assert!(sender < 8 && active & (1 << sender) != 0);
        let mut pending = requested & active & !(1 << sender);
        while pending != 0 {
            let cluster = self.affinity(pending.trailing_zeros() as usize) >> 8;
            let mut list = 0u64;
            while pending != 0 {
                let affinity = self.affinity(pending.trailing_zeros() as usize);
                if affinity >> 8 != cluster { break; }
                list |= 1 << (affinity & 0xff);
                pending &= pending - 1;
            }
            send((cluster << 16) | list);
        }
    }

    pub fn gic(self) -> (usize, usize, usize) {
        match self {
            Self::Virt => (0x08000000, 0x080a0000, 0xf60000),
            Self::Lenovo => (0x0f200000, 0x0f300000, 0x100000),
        }
    }
}

#[test]
fn reschedule_only_active_remote_cpus_by_affinity() {
    let mut writes = Vec::new();
    Board::Virt.reschedule_targets(1, 0x0f, 0xf3, |v| writes.push(v));
    assert_eq!(writes, [1]);
    writes.clear();
    Board::Lenovo.reschedule_targets(5, 0x7f, 0xff, |v| writes.push(v));
    assert_eq!(writes, [0x0f, 0x10005]);
    Board::Lenovo.reschedule_targets(4, 0xff, 0x90, |v| writes.push(v));
    assert_eq!(writes[2..], [0x10008]);
    Board::Virt.reschedule_targets(0, 1, 0xff, |_| panic!("self IPI"));
}

fn word(bytes: &[u8], offset: usize) -> Option<usize> {
    Some(u32::from_be_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?) as usize)
}

fn string(data: &[u8]) -> Option<&[u8]> {
    data.get(..data.iter().position(|&b| b == 0)?)
}

#[derive(Default, Copy, Clone)]
struct Node<'a> {
    name: &'a [u8],
    compatible: &'a [u8],
    reg: &'a [u8],
    method: &'a [u8],
    interrupts: &'a [u8],
    disabled: bool,
}

pub fn detect(data: &[u8], board: Board) -> Option<usize> {
    if word(data, 0)? != 0xd00dfeed || word(data, 4)? != data.len() { return None; }
    let block = |start, len| {
        let at = word(data, start)?;
        data.get(at..at + word(data, len)?)
    };
    let mut tokens = block(8, 36)?;
    let strings = block(12, 32)?;
    let mut nodes = [Node::default(); 32];
    let mut depth = 0usize;
    let mut mask = 0u16;
    let (mut gic, mut timer, mut psci) = (false, false, false);
    let cell = if board == Board::Virt { 4 } else { 8 };
    let (dist, redist, size) = board.gic();
    loop {
        let token = word(tokens, 0)?;
        tokens = tokens.get(4..)?;
        match token {
            1 => {
                let name = string(tokens)?;
                let disabled = depth > 0 && nodes[depth - 1].disabled;
                *nodes.get_mut(depth)? = Node { name, disabled, ..Node::default() };
                depth += 1;
                tokens = tokens.get((name.len() + 4) & !3..)?;
            }
            2 => {
                depth = depth.checked_sub(1)?;
                let n = nodes[depth];
                if n.disabled { continue; }
                if depth == 2 && nodes[1].name == b"cpus" && n.name.starts_with(b"cpu@") {
                    if n.reg.len() != cell ||
                        (cell == 8 && word(n.reg, 0)? != 0) { return None; }
                    let id = word(n.reg, cell - 4)? as u64;
                    let cpu = (0..8).find(|&i| board.affinity(i) == id)?;
                    if n.method != b"psci" && !(cpu == 0 && n.method.is_empty()) { return None; }
                    if mask & (1 << cpu) != 0 { return None; }
                    mask |= 1 << cpu;
                }
                match n.compatible {
                    b"arm,gic-v3" => {
                        let expected = [dist, 0x10000, redist, size];
                        let width = 12 - cell;
                        if gic || n.reg.len() != 4 * width { return None; }
                        for (i, v) in expected.iter().enumerate() {
                            if width == 8 && word(n.reg, i * width)? != 0 { return None; }
                            if word(n.reg, (i + 1) * width - 4)? != *v { return None; }
                        }
                        gic = true;
                    }
                    b"arm,armv8-timer" => {
                        timer = word(n.interrupts, 24)? == 1
                            && word(n.interrupts, 28)? == if board == Board::Virt { 11 } else { 3 };
                    }
                    b"arm,psci-1.0" | b"arm,psci-0.2" => {
                        psci = n.method == if board == Board::Virt { b"hvc" } else { b"smc" };
                    }
                    _ => {}
                }
            }
            3 => {
                let len = word(tokens, 0)?;
                let key = string(strings.get(word(tokens, 4)?..)?)?;
                let val = tokens.get(8..8+len)?;
                tokens = tokens.get((len + 11) & !3..)?;
                let n = nodes.get_mut(depth.checked_sub(1)?)?;
                match key {
                    b"reg" => n.reg = val,
                    b"compatible" => n.compatible = string(val)?,
                    b"method" | b"enable-method" => n.method = string(val)?,
                    b"interrupts" => n.interrupts = val,
                    b"status" => n.disabled |= !matches!(string(val)?, b"ok" | b"okay"),
                    _ => {}
                }
            }
            4 => {}
            9 if depth == 0 => {
                let count = mask.count_ones() as usize;
                return (gic && timer && psci && count != 0 && mask == (1 << count) - 1)
                    .then_some(count);
            }
            _ => return None,
        }
    }
}
