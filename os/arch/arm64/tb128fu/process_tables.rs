//! A child shares the boot tree except for the four private process ranges.
//! Build in final storage before dispatch. All addresses below live in L1[1].
use crate::mmu::{Tables, PAGE, RAM, USER, RO, PXN, XN, AF};

pub const CODE: usize = 0x42000000;
pub const NG: u64 = 1 << 11;
const BLOCK: usize = 2 << 20;
pub type Root = Tables<6>;

// TCR_EL1.AS=0. ASID uses TTBR0_EL1[55:48], with [63:56] reserved.
pub fn ttbr(root: usize, slot: u8) -> u64 {
    root as u64 | (u64::from(slot) << 48)
}

pub fn leaf<const N: usize>(tree: &Tables<N>, entry: u64) -> usize {
    assert_eq!(entry & 3, 3);
    (entry as usize - tree.0.as_ptr() as usize) / PAGE
}

pub fn code<const N: usize>(tree: &mut Tables<N>) -> &mut [u64; 512] {
    let l2 = leaf(tree, tree.0[0][1]);
    let l3 = leaf(tree, tree.0[l2][(CODE >> 21) & 511]);
    &mut tree.0[l3]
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
