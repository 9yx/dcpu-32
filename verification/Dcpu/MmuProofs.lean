import Dcpu.Memory

namespace Dcpu

/-- The specified low twelve bits for each permitted U-mode access. -/
def Access.listedPteFlags (kind : Access) (flags : Word) : Prop :=
  match kind with
  | .fetch => flags = 0x19 ∨ flags = 0x1b
  | .read => flags = 0x13 ∨ flags = 0x17 ∨ flags = 0x1b
  | .write | .cas => flags = 0x17

private theorem listed_flags_reserved_clear (kind : Access) (flags : Word)
    (listed : kind.listedPteFlags flags) : flags &&& 0xfe0 = 0 := by
  cases kind <;> simp only [Access.listedPteFlags] at listed
  · rcases listed with rfl | rfl <;> decide
  · rcases listed with rfl | rfl | rfl <;> decide
  · rw [listed]; decide
  · rw [listed]; decide

private theorem low_pte_matrix (kind : Access) (flags : Fin 32) :
    kind.accepts flags.val.toUInt32 = true ↔ kind.listedPteFlags flags.val.toUInt32 := by
  cases kind <;> simp only [Access.listedPteFlags] <;> revert flags <;> decide

private theorem accepts_lower_bits (kind : Access) (pte : Word) :
    kind.accepts pte = kind.accepts (pte &&& 0xfff) := by
  simp only [Access.accepts, validUserLeaf, UInt32.and_assoc] <;> rfl

/-- The complete U-mode permission matrix, independent of the physical frame.
    After ruling out reserved bits, kernel reduction checks the five flag bits. -/
theorem user_pte_matrix (kind : Access) (pte : Word) :
    kind.accepts pte = true ↔ kind.listedPteFlags (pte &&& 0xfff) := by
  by_cases reserved : pte &&& 0xfe0 = 0
  · have small : (pte &&& 0x1f).toNat < 32 := by
      rw [UInt32.toNat_and]
      exact Nat.and_lt_two_pow _ (by decide : (0x1f : Word).toNat < 2^5)
    have low : pte &&& 0xfff = pte &&& 0x1f := by
      apply UInt32.toNat_inj.mp
      have zero : pte.toNat &&& 0xfe0 = 0 := by simpa using congrArg UInt32.toNat reserved
      calc
        (pte &&& 0xfff).toNat = pte.toNat &&& (31 ||| 0xfe0) := rfl
        _ = (pte.toNat &&& 31) ||| (pte.toNat &&& 0xfe0) := Nat.and_or_distrib_left ..
        _ = (pte &&& 31).toNat := by simp [zero]
    rw [accepts_lower_bits, low]
    simpa [Nat.toUInt32] using low_pte_matrix kind ⟨(pte &&& 0x1f).toNat, small⟩
  · constructor
    · intro accepted
      simp [Access.accepts, validUserLeaf, reserved] at accepted
    · intro listed
      have clear := listed_flags_reserved_clear kind (pte &&& 0xfff) listed
      have masked : (pte &&& 0xfff) &&& 0xfe0 = pte &&& 0xfe0 := by
        rw [UInt32.and_assoc]
        rfl
      exact (reserved (masked ▸ clear)).elim

theorem walk_indices_in_page (va : Word) :
    va.toNat / 2^22 < 1024 ∧ va.toNat / 4096 % 1024 < 1024 := by
  constructor
  · have bound := va.toNat_lt
    omega
  · exact Nat.mod_lt _ (by decide)

/-- Every successful table-word read stays inside a full aligned RAM page. -/
theorem table_word_in_ram (s : State) (base index : Nat) (word : Word)
    (slot : index < 1024) (ok : tableEntry s base index = some word) :
    base % 4096 = 0 ∧ base + 4 * index + 4 ≤ s.board.ramBytes := by
  by_cases bounds : base % 4096 = 0 ∧ base + 4096 ≤ s.board.ramBytes
  · exact ⟨bounds.1, by have := bounds.2; omega⟩
  · simp [tableEntry, bounds] at ok

/-- Rejecting a leaf after alignment raises a page fault before any transaction. -/
theorem rejected_user_pte (s : State) (kind : Access) (va pte value replacement : Word)
    (width : Nat) (user : s.kernel = false) (aligned : va.toNat % width = 0)
    (mapped : leaf s va = some pte) (denied : kind.accepts pte = false) :
    access s kind va width value replacement = .error ⟨7 + kind.index, va⟩ := by
  simp [access, authorize, translate, guard, user, aligned, mapped, denied] <;> rfl

/-- The kernel's file-end marker never authorizes a hardware transaction. -/
theorem file_end_marker_faults (s : State) (kind : Access) (va pte value replacement : Word)
    (width : Nat) (protection : Fin 8) (user : s.kernel = false)
    (aligned : va.toNat % width = 0)
    (mapped : leaf s va = some pte)
    (marker : pte &&& (0xfff : Word) = ((0x30 : Word) ||| (protection.val.toUInt32 <<< (1 : Word)))) :
    access s kind va width value replacement = .error ⟨7 + kind.index, va⟩ := by
  have denied : kind.accepts ((0x30 : Word) ||| (protection.val.toUInt32 <<< (1 : Word))) = false := by
    clear marker
    cases kind <;> revert protection <;> decide
  have rejects : kind.accepts pte = false := by
    rw [accepts_lower_bits, marker]
    exact denied
  exact rejected_user_pte s kind va pte value replacement width user aligned mapped rejects

/-- Even an accepted executable leaf cannot reach a device or a physical hole. -/
theorem user_executable_outside_ram (s : State) (kind : Access) (va pte value replacement : Word)
    (width : Nat) (user : s.kernel = false) (aligned : va.toNat % width = 0)
    (mapped : leaf s va = some pte) (allowed : kind.accepts pte = true)
    (executable : (fromLeaf pte va).executable = true)
    (outside : s.board.ramBytes < (fromLeaf pte va).pa.toNat + width) :
    access s kind va width value replacement = .error ⟨10 + kind.index, va⟩ := by
  simp [access, authorize, translate, guard, user, aligned, mapped, allowed, classify,
    Nat.not_le.mpr outside, executable] <;> rfl

end Dcpu
