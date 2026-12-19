//! A child shares the boot tree except for the four private process ranges.
//! Build in final storage before dispatch. All addresses below live in L1[1].
use crate::mmu::{Tables, PAGE, RAM, USER, RO, PXN, XN, AF, NG};

pub const CODE: usize = 0x42000000;
const BLOCK: usize = 2 << 20;
pub type Root = Tables<6>;

pub fn leaf<const N: usize>(tree: &Tables<N>, entry: u64) -> usize {
    assert_eq!(entry & 3, 3);
    (entry as usize - tree.0.as_ptr() as usize) / PAGE
}

// The rendezvous page is adjacent to the client's stack and lives in
// its private L3. Only permissions may differ from the identity mapping.
pub fn rendezvous(tree: &mut Root, va: usize, grant: bool) {
    let l3 = leaf(tree, tree.0[1][(va >> 21) & 511]);
    let entry = &mut tree.0[l3][(va >> 12) & 511];
    let closed = va as u64 | RAM | NG | AF | XN | 3;
    assert_eq!(*entry, if grant { closed } else { closed | USER });
    unsafe { core::ptr::write_volatile(entry, if grant { closed | USER } else { closed }); }
}

pub fn code<const N: usize>(tree: &mut Tables<N>) -> &mut [u64; 512] {
    let l2 = leaf(tree, tree.0[0][1]);
    let l3 = leaf(tree, tree.0[l2][(CODE >> 21) & 511]);
    &mut tree.0[l3]
}

// Every boot mapping replaced by build() must also be ASID-local.
// A global boot translation could otherwise survive a switch to a child.
pub fn check_private<const N: usize>(boot: &Tables<N>, regions: [(usize, usize, usize); 4]) {
    let l2 = leaf(boot, boot.0[0][1]);
    for (start, len, _) in regions {
        for va in (start..start + len).step_by(PAGE) {
            let l3 = leaf(boot, boot.0[l2][(va >> 21) & 511]);
            let entry = boot.0[l3][(va >> 12) & 511];
            assert_eq!(entry & (NG | 3), NG | 3);
        }
    }
}

// Only modify private L3 copies. For whole shared subtrees change the
// child's table descriptor, never the boot/service leaves. The trailing
// partial block of each dedicated range contains no other EL0 mappings.
pub fn restrict(tree: &mut Root, ranges: [(usize, usize); 5]) {
    crate::mmu::restrict_devices(&mut tree.0[0]);
    for (mut va, end) in ranges {
        while va < end {
            let index = (va >> 21) & 511;
            let limit = (va & !(BLOCK - 1)) + BLOCK;
            let desc = tree.0[1][index];
            let base = tree.0.as_ptr() as usize;
            if (base..base + size_of::<Root>()).contains(&(desc as usize)) {
                let l3 = leaf(tree, desc);
                for addr in (va..limit.min(end)).step_by(PAGE) {
                    let entry = &mut tree.0[l3][(addr >> 12) & 511];
                    assert_eq!(*entry & (USER | NG | 3), USER | NG | 3);
                    *entry &= !USER;
                }
            } else {
                assert_eq!(va % BLOCK, 0);
                crate::mmu::restrict_table(&mut tree.0[1][index]);
            }
            va = limit;
        }
    }
}

pub fn build<const N: usize>(
    tree: &mut Root, boot: &Tables<N>, bank: usize,
    regions: [(usize, usize, usize); 4], published: bool,
) {
    let base = tree.0.as_ptr() as usize;
    let parent = leaf(boot, boot.0[0][1]);
    tree.0[0] = boot.0[0];
    tree.0[0][1] = (base + PAGE) as u64 | 3;
    tree.0[1] = boot.0[parent];
    let mut next = 2;
    for (start, len, offset) in regions {
        assert!(start >> 30 == 1 && (start + len - 1) >> 30 == 1);
        let mut va = start;
        while va < start + len {
            let pa = bank + offset + va - start;
            let index = (va >> 21) & 511;
            let end = (start + len).min((va & !(BLOCK - 1)) + BLOCK);
            let attr = RAM | NG | AF | if va == CODE {
                if published { USER | RO | PXN } else { XN }
            } else { USER | XN };
            // Aligned staging and scratch blocks never change permissions.
            if va != CODE && end - va == BLOCK && pa % BLOCK == 0 {
                tree.0[1][index] = pa as u64 | attr | 1;
            } else {
                // Preserve adjacent shared pages around the stack and data.
                let src = leaf(boot, boot.0[parent][index]);
                tree.0[next] = boot.0[src];
                tree.0[1][index] = (base + next * PAGE) as u64 | 3;
                for delta in (0..end - va).step_by(PAGE) {
                    tree.0[next][((va + delta) >> 12) & 511] = (pa + delta) as u64 | attr | 3;
                }
                next += 1;
            }
            va = end;
        }
    }
}
