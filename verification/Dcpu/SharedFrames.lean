import Std

namespace Dcpu.SharedFrames

/-- Owners identify mappings. The owner list records the page tables independently
of the allocation bit and the reference count stored in the frame pool. -/
structure Frame where
  used : Bool
  sharedRefs : Nat
  owners : List Nat
  contents : Nat
  deriving DecidableEq

structure WellFormed (f : Frame) : Prop where
  distinct : f.owners.Nodup
  allocated : f.used = true ↔ 0 < f.owners.length
  byteBound : f.sharedRefs ≤ 255
  privateCount : f.sharedRefs = 0 → f.owners.length ≤ 1
  sharedCount : 0 < f.sharedRefs → f.sharedRefs = f.owners.length

def install (owner : Nat) (shared : Bool) : Frame :=
  ⟨true, if shared then 1 else 0, [owner], 0⟩

def retain (f : Frame) (child : Nat) : Frame :=
  { f with sharedRefs := f.sharedRefs + 1, owners := child :: f.owners }

def release (f : Frame) (owner : Nat) : Frame :=
  { f with used := decide (1 < f.sharedRefs), sharedRefs := f.sharedRefs - 1,
           owners := f.owners.erase owner }

inductive Replacement where
  | reused (page : Frame)
  | detached (oldPage newPage : Frame)
  deriving DecidableEq

/-- Replacement of one mapped page. The caller has already checked capacity. -/
def replace (f : Frame) (owner : Nat) (shared fresh : Bool) : Option Replacement :=
  if 1 < f.sharedRefs then
    if fresh then some (.detached (release f owner) (install owner shared)) else none
  else some (.reused (install owner shared))

theorem install_wellFormed (owner : Nat) (shared : Bool) : WellFormed (install owner shared) := by
  cases shared <;> constructor <;> simp [install]

theorem retain_wellFormed {f : Frame} {child : Nat} (valid : WellFormed f)
    (shared : 0 < f.sharedRefs) (room : f.sharedRefs < 255) (fresh : child ∉ f.owners) :
    WellFormed (retain f child) := by
  have count := valid.sharedCount shared
  have used := valid.allocated.mpr (by omega)
  constructor
  · simp [retain, fresh, valid.distinct]
  · simp [retain, used]
  · simp [retain]; omega
  · simp [retain]
  · simp [retain, count]

theorem retain_grants_same_contents (f : Frame) (child : Nat) :
    child ∈ (retain f child).owners ∧ (retain f child).contents = f.contents := by
  simp [retain]

theorem multiple_owners {f : Frame} (valid : WellFormed f) :
    1 < f.sharedRefs ↔ 1 < f.owners.length := by
  by_cases zero : f.sharedRefs = 0
  · have one := valid.privateCount zero
    omega
  · have count := valid.sharedCount (by omega)
    omega

theorem release_wellFormed {f : Frame} {owner : Nat} (valid : WellFormed f)
    (current : owner ∈ f.owners) : WellFormed (release f owner) := by
  have length := List.length_erase_of_mem current
  refine ⟨valid.distinct.erase owner, ?_, ?_, ?_, ?_⟩
  · simp only [release, decide_eq_true_eq, length]
    rw [multiple_owners valid]
    omega
  · simp only [release]
    have bound := valid.byteBound
    omega
  · simp only [release, length]
    intro last
    by_cases zero : f.sharedRefs = 0
    · have one := valid.privateCount zero
      omega
    · have count := valid.sharedCount (by omega)
      omega
  · simp only [release, length]
    intro someLeft
    have count := valid.sharedCount (by omega)
    omega

theorem release_other {f : Frame} {owner peer : Nat} (valid : WellFormed f)
    (current : owner ∈ f.owners) (other : peer ≠ owner) (held : peer ∈ f.owners) :
    peer ∈ (release f owner).owners ∧ (release f owner).used = true ∧
      (release f owner).contents = f.contents := by
  have stays := (List.mem_erase_of_ne other).mpr held
  exact ⟨stays, (release_wellFormed valid current).allocated.mpr (List.length_pos_of_mem stays), rfl⟩

theorem release_last {f : Frame} {owner : Nat} (valid : WellFormed f)
    (last : f.owners = [owner]) : (release f owner).used = false ∧
      (release f owner).sharedRefs = 0 := by
  have current : owner ∈ f.owners := by simp [last]
  have freed := release_wellFormed valid current
  constructor
  · simpa [release, last] using freed.allocated
  · by_cases zero : (release f owner).sharedRefs = 0
    · exact zero
    · have positive := Nat.pos_of_ne_zero zero
      exact (freed.sharedCount positive).trans (by simp [release, last])

theorem replace_wellFormed {f : Frame} {owner : Nat} (valid : WellFormed f)
    (current : owner ∈ f.owners) (shared fresh : Bool) :
    match replace f owner shared fresh with
    | none => True
    | some (.reused page) => WellFormed page
    | some (.detached oldPage newPage) => WellFormed oldPage ∧ WellFormed newPage := by
  by_cases multiple : 1 < f.sharedRefs
  · cases fresh <;> simp [replace, multiple, release_wellFormed valid current, install_wellFormed]
  · simp [replace, multiple, install_wellFormed]

theorem replace_with_peer {f : Frame} {owner peer : Nat} (valid : WellFormed f)
    (current : owner ∈ f.owners) (other : peer ≠ owner) (held : peer ∈ f.owners)
    (shared : Bool) :
    replace f owner shared false = none ∧
    replace f owner shared true = some (.detached (release f owner) (install owner shared)) ∧
    peer ∈ (release f owner).owners ∧
    (release f owner).used = true ∧ (release f owner).contents = f.contents ∧
    (install owner shared).contents = 0 := by
  obtain ⟨stays, used, data⟩ := release_other valid current other held
  have multiple : 1 < f.sharedRefs := by simpa [release] using used
  simp [replace, multiple, stays, used, data, install]

-- The Rust kernel regression uses the same value and sequence of transitions.
example :
    let parent := { install 1 true with contents := 17 }
    let both := retain parent 2
    let original := release both 2
    replace both 2 false false = none ∧
    replace both 2 false true = some (.detached original (install 2 false)) ∧
    original.used = true ∧ original.sharedRefs = 1 ∧ original.contents = 17 ∧
    (release original 1).used = false := by decide

end Dcpu.SharedFrames
