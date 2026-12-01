import Dcpu.Proofs

namespace Dcpu

private theorem bind_ok (f : α → Except ε β) (x : α) :
    (Except.ok x >>= f) = f x := rfl

private theorem read_written_bytes (m : RAM) (p v n : Nat) (fits : v < 256^n) :
    readBytes (writeBytes m p v n) p n = v := by
  induction n generalizing m p v with
  | zero => simp [readBytes]; omega
  | succ n ih =>
    have tail : v / 256 < 256^n := Nat.div_lt_of_lt_mul (by
      simpa [Nat.pow_succ, Nat.mul_comm] using fits)
    rw [writeBytes, readBytes, write_outside _ _ _ _ _ (by omega),
      Std.TreeMap.getD_insert_self, ih _ _ _ tail]
    simpa [Nat.toUInt8, UInt8.toNat_ofNat] using Nat.mod_add_div v 256

theorem read_written_word (m : RAM) (pa : Word) (v : Word) :
    (readBytes (writeBytes m pa.toNat v.toNat 4) pa.toNat 4).toUInt32 = v := by
  rw [read_written_bytes m pa.toNat v.toNat 4 v.toNat_lt]
  simp

/-- Every RAM CAS returns the word it read. A miss leaves all state alone.
    A hit commits one word write and reports the same physical bus effect. -/
theorem cas_perform_ram (s : State) (va pa expected replacement : Word) :
    let old := (readBytes s.mem pa.toNat 4).toUInt32
    perform s .cas (.ram pa) va 4 expected replacement =
      .ok (old, if old = expected then
        {s with mem := writeBytes s.mem pa.toNat replacement.toNat 4,
                effect := ⟨1,pa,4,replacement⟩}
      else s) := by
  dsimp only
  by_cases hit : (readBytes s.mem pa.toNat 4).toUInt32 = expected
  · simp [perform, hit, Nat.mod_eq_of_lt replacement.toNat_lt] <;> rfl
  · simp [perform, hit] <;> rfl

/-- Alignment and translation have succeeded, but the selected physical word
    does not fit in RAM. CAS cannot produce a device transaction. -/
theorem cas_non_ram_fault (s : State) (va expected replacement : Word) (m : Mapping)
    (aligned : va.toNat % 4 = 0) (mapped : translate s .cas va = some m)
    (outside : ¬ m.pa.toNat + 4 ≤ s.board.ramBytes) :
    access s .cas va 4 expected replacement = .error ⟨12,va⟩ := by
  have denied : authorize s .cas va 4 = .error ⟨12,va⟩ := by
    simp [authorize, aligned, mapped, classify, outside, Access.index] <;> rfl
  unfold access
  rw [denied]
  rfl

def casInsn (d a b : Fin 16) : Instruction :=
  ⟨0x29, ⟨payloadR d a b, by
    have hd := d.isLt
    have ha := a.isLt
    have hb := b.isLt
    simp only [payloadR, Nat.reducePow]
    omega⟩, by
    change valid 41 (payloadR d a b) = true
    have padding := congrArg (fun x : Nat × Nat × Nat × Nat => x.2.2.2) (fieldsR d a b)
    simpa [valid] using padding⟩

/-- The address, expected value, and replacement are read before updating the
    destination. This formula includes all aliases between source and destination. -/
theorem execute_cas (s : State) (d a b : Fin 16) :
    execute s (casInsn d a b) = (do
      let (old, t) ← access {s with pc := s.pc+4} .cas (s.reg a) 4 (s.reg d) (s.reg b)
      return t.setReg d old) := by
  have fields := fieldsR d a b
  have hd := congrArg (fun x : Nat × Nat × Nat × Nat => x.1) fields
  have ha := congrArg (fun x : Nat × Nat × Nat × Nat => x.2.1) fields
  have hb := congrArg (fun x : Nat × Nat × Nat × Nat => x.2.2.1) fields
  dsimp only at hd ha hb
  have opcode : (casInsn d a b).op.val = 41 := rfl
  have payload : (casInsn d a b).payload.val = payloadR d a b := rfl
  simp [execute, opcode, payload, hd, ha, hb]

private theorem instruction_decoded (s fetched : State) (w : Word) (i : Instruction)
    (fetch : access s .fetch s.pc 4 = .ok (w, fetched)) (decoded : decode w = some i) :
    instruction s = execute s i := by
  simp only [instruction, fetch, bind_ok, decoded]

/-- With no boundary IRQ, a fetched CAS retires with exactly one conditional
    RAM update and the old word routed through the destination register port. -/
theorem step_cas_ram (s : State) (d a b : Fin 16) (pa : Word) (fetched : State)
    (running : s.phase = .running) (noIRQ : (s.ie && s.board.ip != 0) = false)
    (fetch : access {s with phase := .running, effect := {}} .fetch s.pc 4 =
      .ok (encode (casInsn d a b), fetched))
    (allowed : authorize {s with phase := .running, effect := {}, pc := s.pc+4}
      .cas (s.reg a) 4 = .ok (.ram pa)) :
    let old := (readBytes s.mem pa.toNat 4).toUInt32
    let next : State := {s with phase := .running, effect := {}, pc := s.pc+4}
    let t := if old = s.reg d then
      {next with mem := writeBytes s.mem pa.toNat (s.reg b).toNat 4,
                 effect := ⟨1,pa,4,s.reg b⟩}
      else next
    step s = some (t.setReg d old) := by
  intro old next result
  let ready : State := {s with phase := .running, effect := {}}
  have transaction : access next .cas (s.reg a) 4 (s.reg d) (s.reg b) = .ok (old, result) := by
    have allowed' : authorize next .cas (s.reg a) 4 = .ok (.ram pa) := allowed
    unfold access
    rw [allowed']
    exact cas_perform_ram next (s.reg a) pa (s.reg d) (s.reg b)
  have executed : execute ready (casInsn d a b) = .ok (result.setReg d old) := by
    rw [execute_cas]
    change (do
      let (v, t) ← access next .cas (s.reg a) 4 (s.reg d) (s.reg b)
      return t.setReg d v) = _
    rw [transaction]
    rfl
  have fetched' : access ready .fetch s.pc 4 = .ok (encode (casInsn d a b), fetched) := fetch
  have instruction' : instruction ready = .ok (result.setReg d old) := by
    exact (instruction_decoded ready fetched _ _ fetched' (decode_encode _)).trans executed
  have boundary : step s = some (finish ready (instruction ready)) := by
    simp [step, running, guard, noIRQ, ready]
  simp only [boundary, instruction', finish]

end Dcpu
