//! ARM64 boot-image layout and board SVC gate. No register or device access.
use crate::board_call::BoardCall;

pub fn boot_code(pc: u64) -> bool {
    (0x40500000..0x40800000).contains(&pc)
}

pub fn board_call(root: u32, pc: u64, op: u64) -> Option<BoardCall> {
    if !boot_code(pc) {
        return None;
    }
    BoardCall::decode(root, op)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_calls_require_both_role_and_boot_code() {
        for op in 0..=63 {
            for root in [0, 1, 2, u32::MAX] {
                let allowed = (root == 0 && (25..=62).contains(&op))
                    || (root == 1 && (12..=24).contains(&op));
                for pc in [0x40500000, 0x407fffff] {
                    assert_eq!(board_call(root, pc, op).map(|call| call as u64), allowed.then_some(op));
                    assert_eq!(board_call(root, pc, op | (1 << 16)), None);
                }
                for pc in [0x404fffff, 0x40800000, 0x140500000] {
                    assert_eq!(board_call(root, pc, op), None);
                }
            }
        }
    }
}

/// Binds a console request to one direct child, then to that image only.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Handoff {
    Idle,
    Armed(BoardCall),
    Bound(usize, BoardCall),
    Ready(usize, BoardCall, u32),
    Pair(usize, usize, BoardCall),
    Family { leader: usize, members: u32 },
}

impl Handoff {
    pub fn forked(self, parent: u32, slot: usize) -> Self {
        match self {
            Self::Family { leader, members } if parent as usize == leader && slot != leader && (2..32).contains(&slot) =>
                Self::Family { leader, members: members | (1 << slot) },
            Self::Armed(mode) if parent == 0 => Self::Bound(slot, mode),
            Self::Ready(id, mode @ (BoardCall::ArmPairTest | BoardCall::ArmForkRun), _) if id == parent as usize && id != slot =>
                Self::Pair(id, slot, mode),
            Self::Bound(id, _) if id == slot => Self::Idle,
            _ => self.replaced(slot),
        }
    }

    pub fn replaced(self, slot: usize) -> Self {
        match self {
            Self::Family { leader, .. } if slot == leader => Self::Idle,
            Self::Family { leader, members } if slot < 32 =>
                Self::Family { leader, members: members & !(1 << slot) },
            Self::Pair(a, b, _) if a == slot || b == slot => Self::Idle,
            Self::Ready(id, ..) if id == slot => Self::Idle,
            _ => self,
        }
    }

    pub fn published(self, slot: usize) -> Self {
        match self {
            Self::Bound(id, BoardCall::ArmSlotRun) if id == slot && (2..32).contains(&id) =>
                Self::Family { leader: id, members: 1 << id },
            Self::Bound(id, BoardCall::ArmSlotRun) if id == slot => Self::Idle,
            Self::Bound(id, mode) if id == slot => Self::Ready(slot, mode, 0),
            _ => self.replaced(slot),
        }
    }

    pub fn selected(self, slot: usize) -> Option<(BoardCall, u32)> {
        match self {
            Self::Ready(_, BoardCall::ArmPairTest | BoardCall::ArmForkRun, _) => None,
            Self::Ready(id, mode, completed) if id == slot => Some((mode, completed)),
            _ => None,
        }
    }

    pub fn returned(self, success: bool) -> Self {
        match self {
            Self::Ready(id, BoardCall::ArmMigration, n) if success && n < 6 =>
                Self::Ready(id, BoardCall::ArmMigration, n + 1),
            _ => Self::Idle,
        }
    }
}

#[test]
fn handoff_follows_one_image_across_service_calls() {
    use Handoff::*;
    let mode = BoardCall::ArmMigration;
    let request = Armed(mode);
    assert_eq!(request.forked(2, 3), request);
    let bound = request.forked(0, 2);
    assert_eq!(bound.selected(2), None);
    assert_eq!(bound.forked(0, 2), Idle);
    let mut run = bound.replaced(2).published(2);
    for n in 0..7 {
        assert_eq!(run.selected(1), None);
        assert_eq!(run.forked(2, 3).selected(2), Some((mode, n)));
        assert_eq!(run.forked(0, 2), Idle);
        assert_eq!(run.replaced(2), Idle);
        assert_eq!(run.published(2), Idle);
        assert_eq!(run.returned(false), Idle);
        run = run.returned(true);
    }
    assert_eq!(run, Idle);
    assert_eq!(Ready(2, BoardCall::ArmAppTest, 0).returned(true), Idle);
}

#[test]
fn family_tracks_only_direct_children_of_the_published_image() {
    use Handoff::*;
    let leader = Armed(BoardCall::ArmSlotRun).forked(0, 2).published(2);
    assert_eq!(leader, Family { leader: 2, members: 4 });
    let family = leader.forked(2, 3).forked(2, 4);
    assert_eq!(family, Family { leader: 2, members: 28 });
    assert_eq!(family.forked(3, 5), family);
    assert_eq!(family.published(3).forked(5, 4), leader);
    assert_eq!(family.replaced(2), Idle);
}

#[test]
fn pair_requires_the_published_child_to_fork() {
    use Handoff::*;
    let bound = Armed(BoardCall::ArmPairTest).forked(0, 2);
    assert_eq!(bound.forked(2, 3), bound);
    let ready = bound.published(2);
    assert_eq!(ready.selected(2), None);
    assert_eq!(ready.forked(4, 3), ready);
    let pair = ready.forked(2, 3);
    assert_eq!(pair, Pair(2, 3, BoardCall::ArmPairTest));
    for slot in [2, 3] {
        assert_eq!(pair.replaced(slot), Idle);
        assert_eq!(pair.forked(4, slot), Idle);
    }
}
