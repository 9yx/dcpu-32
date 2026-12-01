import Dcpu.Proofs

namespace Dcpu

private theorem offset_toInt {width : Nat} (key first : BitVec width) :
    ((key - first).toNat : Int) = (key.toInt - first.toInt) % (2 ^ width) := by
  have encoded : BitVec.ofInt width (key.toInt - first.toInt) = key - first := by
    rw [Int.sub_eq_add_neg, BitVec.ofInt_add, BitVec.ofInt_neg,
      BitVec.ofInt_toInt, BitVec.ofInt_toInt, BitVec.sub_eq_add_neg]
  rw [← encoded, BitVec.toNat_ofInt, Int.natCast_pow]
  exact Int.toNat_of_nonneg (Int.emod_nonneg _ (Int.pow_ne_zero (by decide)))

/-- LLVM subtracts the first case at the original key width before testing
    the unsigned distance. The check is valid across the sign boundary. -/
theorem jump_table_guard {width : Nat} (key first last : BitVec width)
    (ordered : first.toInt ≤ last.toInt) :
    key - first ≤ last - first ↔ first.toInt ≤ key.toInt ∧ key.toInt ≤ last.toInt := by
  simp only [BitVec.le_def, ← Int.ofNat_le, offset_toInt]
  have keyLow : -(2 ^ width) ≤ 2 * key.toInt := BitVec.le_two_mul_toInt
  have keyHigh : 2 * key.toInt < 2 ^ width := BitVec.two_mul_toInt_lt
  have firstLow : -(2 ^ width) ≤ 2 * first.toInt := BitVec.le_two_mul_toInt
  have firstHigh : 2 * first.toInt < 2 ^ width := BitVec.two_mul_toInt_lt
  have lastHigh : 2 * last.toInt < 2 ^ width := BitVec.two_mul_toInt_lt
  rw [Int.emod_eq_of_lt (by omega : 0 ≤ last.toInt - first.toInt) (by omega)]
  by_cases before : key.toInt < first.toInt
  · rw [Int.emod_eq_add_self_emod, Int.emod_eq_of_lt (by omega) (by omega)]
    omega
  · rw [Int.emod_eq_of_lt (by omega) (by omega)]
    omega

/-- After a wide guard has accepted a key, a table that fits in the target
    address space can use the low word without changing the index. -/
theorem jump_table_index_truncation (index : UInt64) (entries : Nat)
    (inside : index.toNat < entries) (fits : 4 * entries ≤ 2^32) :
    index.toUInt32.toNat = index.toNat := by
  rw [UInt64.toNat_toUInt32, Nat.mod_eq_of_lt (by omega)]

/-- Scaling an in-range index by the entry width gives a whole aligned word
    within the allocated table, including when its last byte is at 2^32-1. -/
theorem jump_table_word (base index : Word) (entries : Nat)
    (aligned : base.toNat % 4 = 0)
    (inside : index.toNat < entries)
    (fits : base.toNat + 4 * entries ≤ 2^32) :
    let address := base + 4 * index
    address.toNat = base.toNat + 4 * index.toNat ∧
      address.toNat % 4 = 0 ∧ address.toNat + 4 ≤ base.toNat + 4 * entries := by
  simp only [UInt32.toNat_add, UInt32.toNat_mul, UInt32.toNat_ofNat, Nat.reduceMod, Nat.reducePow]
  rw [Nat.mod_eq_of_lt (by omega : 4 * index.toNat < 4294967296),
    Nat.mod_eq_of_lt (by omega : base.toNat + 4 * index.toNat < 4294967296)]
  omega

/-- The non-linking indirect jump used after loading an absolute table entry. -/
def jumpFromRegister (source : Fin 16) : Instruction :=
  ⟨0x28, ⟨payloadI 12 source 0, by
    have hs := source.isLt
    simp only [payloadI, Nat.reducePow]
    omega⟩, by
    change (0x12 ≤ 0x28 && 0x28 ≤ 0x28) = true
    decide⟩

theorem execute_jump_from_register (s : State) (source : Fin 16) :
    execute s (jumpFromRegister source) =
      if s.reg source % 4 = 0 then .ok {s with pc := s.reg source}
      else .error ⟨4, s.reg source⟩ := by
  have fields := fieldsI 12 source 0
  have dest := congrArg (fun x : Nat × Nat × Nat => x.1) fields
  have base := congrArg (fun x : Nat × Nat × Nat => x.2.1) fields
  have imm := congrArg (fun x : Nat × Nat × Nat => x.2.2) fields
  dsimp only at dest base imm
  have opcode : (jumpFromRegister source).op.val = 40 := rfl
  have payload : (jumpFromRegister source).payload.val = payloadI 12 source 0 := rfl
  have noOffset : sx 18 0 = 0 := by decide
  by_cases aligned : s.reg source % 4 = 0 <;>
    simp [execute, opcode, payload, dest, base, imm, noOffset, aligned] <;> rfl

/-- With no intervening IRQ, an aligned JALR ZERO only updates the PC. An
    unaligned target raises AlignFetch at the JALR. The aligned target page is
    not consulted until the next fetch. Neither outcome changes the link. -/
theorem step_jump_from_register (s fetched : State) (source : Fin 16)
    (running : s.phase = .running) (noIRQ : (s.ie && s.board.ip != 0) = false)
    (fetch : access {s with phase := .running, effect := {}} .fetch s.pc 4 =
      .ok (encode (jumpFromRegister source), fetched)) :
    let ready : State := {s with phase := .running, effect := {}}
    let target := s.reg source
    step s = some (if target % 4 = 0 then {ready with pc := target}
      else ready.enter ⟨4, target⟩ s.pc) := by
  intro ready target
  have boundary : step s = some (finish ready (instruction ready)) := by
    simp [step, running, guard, noIRQ, ready]
  have observed : access ready .fetch ready.pc 4 =
      .ok (encode (jumpFromRegister source), fetched) := fetch
  have dispatched : instruction ready = execute ready (jumpFromRegister source) := by
    simp only [instruction, observed, Bind.bind, Except.bind, decode_encode]
  have sourceValue : ready.reg source = target := rfl
  rw [boundary, dispatched, execute_jump_from_register, sourceValue]
  by_cases aligned : target % 4 = 0 <;> simp [aligned, finish, ready]

end Dcpu
