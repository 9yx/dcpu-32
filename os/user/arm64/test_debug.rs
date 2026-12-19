#[path = "../../arch/arm64/tb128fu/process_ram.rs"]
mod process_ram;
#[path = "../../arch/arm64/tb128fu/adreno.rs"]
mod adreno;
#[path = "terminal/touch.rs"]
mod touch;
#[path = "terminal/browser.rs"]
mod browser;
#[path = "../../arch/arm64/tb128fu/controls.rs"]
mod controls;
#[path = "terminal/debug.rs"]
mod debug;
mod display {
    pub const WIDTH: usize = 300;
    pub const HEIGHT: usize = 1;
    pub fn pixels() -> impl Iterator<Item = u32> {
        std::iter::repeat_n(0xff123456, 299).chain([0xff112233])
    }
}
#[path = "../../arch/arm64/tb128fu/dwc3.rs"]
mod dwc3;

#[path = "../../arch/arm64/mmu.rs"]
mod mmu;
#[path = "../../arch/arm64/tb128fu/process_tables.rs"]
mod process_tables;

#[test]
fn process_roots_keep_neighbors_and_reset_exec_permissions() {
    use mmu::{Tables, PAGE, RAM, USER, RO, PXN, XN, AF, NG};
    use process_tables::{build, code, leaf, Root, CODE};
    const MB: usize = 1 << 20;
    // Force the stack across an L2 boundary to exercise both partial leaves.
    let ranges = [(CODE, 6*MB, 0), (0x41380000, MB, 6*MB),
                  (0x40804000, MB, 7*MB), (0x44c00000, 4*MB, 8*MB)];
    let mut boot = Tables::<20>::empty();
    let mut next = 1;
    for (va, len, _) in ranges {
        boot.map(&mut next, va, va + len, RAM | NG | USER | XN);
    }
    boot.map(&mut next, 0x4804000, 0x4805000, NG | USER | XN);
    let mut service = Root::empty();
    let neighbor = 0x40803000;
    boot.map(&mut next, 0x40800000, neighbor + PAGE, RAM | XN | NG | USER);
    // Console globals span the IPC leaf, whole subtrees and the stack leaf.
    boot.map(&mut next, 0x40904000, 0x41280000, RAM | XN | NG | USER);
    boot.map(&mut next, 0x41480000, 0x41481000, RAM | XN | NG | USER);
    boot.map(&mut next, 0x5c000000, 0x5c001000, RAM | XN | NG | USER);
    process_tables::check_private(&boot, ranges);
    code(&mut boot)[511] &= !NG;
    assert!(std::panic::catch_unwind(|| process_tables::check_private(&boot, ranges)).is_err());
    code(&mut boot)[511] |= NG;
    let mut tree = Root::empty();
    for slot in 2..process_ram::SLOTS {
        let bank = process_ram::bank(slot);
        let ttbr = mmu::ttbr(0x404a9000, slot as u8);
        assert_eq!(ttbr >> 48, slot as u64);
        assert_eq!(ttbr & 0x0000_ffff_ffff_ffff, 0x404a9000);
        for published in [true, false] {
            build(&mut tree, &boot, bank, ranges, published);
            build(&mut service, &boot, bank, ranges, false);
            process_tables::restrict(&mut tree, [(0x40800000, 0x40804000),
                (0x40904000, 0x41280000), (0x41480000, 0x41481000), (0, 0), (0x5c000000, 0x5c001000)]);
            assert_eq!(service.0[0][0], boot.0[0][0]);
            assert_eq!(tree.0[0][0], boot.0[0][0] | (1 << 61));
            for grant in [true, false] {
                process_tables::rendezvous(&mut tree, 0x41480000, grant);
                let stack = leaf(&tree, tree.0[1][(0x41480000 >> 21) & 511]);
                assert_eq!(tree.0[stack][128] & USER != 0, grant);
            }
            let fb = (0x5c000000 >> 21) & 511;
            assert_eq!(tree.0[1][fb], service.0[1][fb] | (1 << 61));
            for va in (0x40a00000usize..0x41200000).step_by(2*MB) {
                let i = (va >> 21) & 511;
                assert_eq!(service.0[1][i], boot.0[leaf(&boot, boot.0[0][1])][i]);
                assert_eq!(tree.0[1][i], service.0[1][i] | (1 << 61));
            }
            for va in [neighbor, 0x41480000, 0x40804000, 0x40903000,
                       0x40904000, 0x409ff000, 0x41200000, 0x4127f000] {
                let read = |root: &Root| {
                    let table = leaf(root, root.0[1][(va >> 21) & 511]);
                    root.0[table][(va >> 12) & 511]
                };
                assert_ne!(read(&service) & USER, 0);
                assert_eq!(read(&tree) & USER != 0, (0x40804000..0x40904000).contains(&va));
                assert_eq!(read(&tree) | USER, read(&service));
            }
            let l2 = leaf(&tree, tree.0[0][1]);
            assert_eq!(l2, 1);
            let adjacent = leaf(&tree, tree.0[l2][(neighbor >> 21) & 511]);
            assert_eq!(tree.0[adjacent][3], neighbor as u64 | RAM | XN | NG | AF | 3);
            for (start, len, offset) in ranges {
                for delta in (0..len).step_by(PAGE) {
                    let va = start + delta;
                    let desc = tree.0[l2][(va >> 21) & 511];
                    let entry = if desc & 3 == 1 {
                        desc | (va as u64 & 0x1ff000) | 2
                    } else {
                        tree.0[leaf(&tree, desc)][(va >> 12) & 511]
                    };
                    let attr = if (CODE..CODE + 2*MB).contains(&va) {
                        if published { USER | RO | PXN } else { XN }
                    } else { USER | XN };
                    assert_eq!(entry, (bank + offset + delta) as u64 | RAM | NG | attr | AF | 3);
                }
            }
            code(&mut tree)[0] = 0;
            assert_ne!(code(&mut boot)[0], 0);
        }
    }
}
