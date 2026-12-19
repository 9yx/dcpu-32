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
    let mut boot = Tables::<16>::empty();
    let mut next = 1;
    for (va, len, _) in ranges {
        boot.map(&mut next, va, va + len, RAM | NG | USER | XN);
    }
    boot.map(&mut next, 0x4804000, 0x4805000, NG | USER | XN);
    let mut service = Tables::<1>::empty();
    let neighbor = 0x40803000;
    boot.map(&mut next, neighbor, neighbor + PAGE, RAM | XN);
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
            build(&mut tree, &mut service, &boot, bank, ranges, published);
            assert_eq!(service.0[0][0], boot.0[0][0]);
            assert_eq!(tree.0[0][0], boot.0[0][0] | (1 << 61));
            assert_eq!(tree.0[0][1..], service.0[0][1..]);
            let l2 = leaf(&tree, tree.0[0][1]);
            assert_eq!(l2, 1);
            let adjacent = leaf(&tree, tree.0[l2][(neighbor >> 21) & 511]);
            assert_eq!(tree.0[adjacent][3], neighbor as u64 | RAM | XN | AF | 3);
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
