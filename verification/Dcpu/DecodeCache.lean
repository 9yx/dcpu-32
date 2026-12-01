import Dcpu.Machine

namespace Dcpu

/-- Every cached instruction carries the successful decode that produced it. -/
structure DecodedWord where
  word : Word
  instruction : Instruction
  correct : decode word = some instruction

abbrev DecodeCache := Fin 256 → Option DecodedWord

def DecodeCache.empty : DecodeCache := fun _ => none

def DecodeCache.slot (pa : Word) : Fin 256 :=
  Fin.ofNat 256 (pa.toNat / 4)

/-- The slot uses the physical address. A hit also requires the word just read
    from RAM. An invalid word does not replace the previous entry. -/
def DecodeCache.probe (cache : DecodeCache) (pa word : Word) :
    Option Instruction × DecodeCache :=
  match (cache (slot pa)).filter (fun entry => entry.word == word) with
  | some entry => (some entry.instruction, cache)
  | none =>
      match h : decode word with
      | none => (none, cache)
      | some instruction =>
          (some instruction, fun index =>
            if index = slot pa then some ⟨word, instruction, h⟩ else cache index)

theorem DecodeCache.probe_matches (cache : DecodeCache) (pa word : Word) :
    (cache.probe pa word).1 = decode word := by
  cases saved : cache (slot pa) with
  | none =>
      simp only [probe, saved, Option.filter]
      split <;> simp_all
  | some entry =>
      by_cases same : entry.word = word
      · have result : decode word = some entry.instruction := same ▸ entry.correct
        simp [probe, saved, Option.filter, same, result]
      · simp [probe, saved, Option.filter, same]
        split <;> simp_all

private def targetAddress : Target → Word
  | .ram pa | .device pa => pa

/-- Resolve the address and read the instruction word before probing the cache.
    A successful decode can fill a slot even if execution subsequently faults. -/
def DecodeCache.instruction (cache : DecodeCache) (s : State) :
    Except Fault State × DecodeCache :=
  match authorize s .fetch s.pc 4 with
  | .error fault => (.error fault, cache)
  | .ok target =>
      match perform s .fetch target s.pc 4 0 0 with
      | .error fault => (.error fault, cache)
      | .ok (word, _) =>
          let result := cache.probe (targetAddress target) word
          match result.1 with
          | none => (.error ⟨2, word⟩, result.2)
          | some i => (execute s i, if i.op.val == 0x2b then empty else result.2)

theorem DecodeCache.instruction_matches (cache : DecodeCache) (s : State) :
    (cache.instruction s).1 = Dcpu.instruction s := by
  cases allowed : authorize s .fetch s.pc 4 with
  | error fault => simp [DecodeCache.instruction, Dcpu.instruction, access, allowed,
      Bind.bind, Except.bind]
  | ok target =>
      cases fetched : perform s .fetch target s.pc 4 0 0 with
      | error fault => simp [DecodeCache.instruction, Dcpu.instruction, access, allowed,
          fetched, Bind.bind, Except.bind]
      | ok pair =>
          obtain ⟨word, next⟩ := pair
          cases decoded : decode word <;>
            simp [DecodeCache.instruction, Dcpu.instruction, access, allowed, fetched,
              Bind.bind, Except.bind, probe_matches, decoded] <;> rfl

theorem DecodeCache.fetch_fault_keeps_cache (cache : DecodeCache) (s : State) (fault : Fault)
    (denied : authorize s .fetch s.pc 4 = .error fault) :
    cache.instruction s = (.error fault, cache) := by
  simp [DecodeCache.instruction, denied]

private def fenceInstruction : Instruction := ⟨0x2b, 0, by decide⟩

theorem DecodeCache.fencei_clears (cache : DecodeCache) (s : State) (pa : Word)
    (allowed : authorize s .fetch s.pc 4 = .ok (.ram pa))
    (word : (readBytes s.mem pa.toNat 4).toUInt32 = encode fenceInstruction) :
    (cache.instruction s).2 = empty := by
  have opcode : (fenceInstruction.op.val == 0x2b) = true := rfl
  simp [DecodeCache.instruction, allowed, perform, word, probe_matches, decode_encode,
    opcode, targetAddress, Pure.pure, Except.pure]

def DecodeCache.step (cache : DecodeCache) (s : State) : Option State × DecodeCache :=
  if s.phase != .halted && s.phase != .fatal then
    if s.phase != .waiting || s.board.ip != 0 then
      let ready : State := {s with phase := .running, effect := {}}
      if ready.ie && ready.board.ip != 0 then (some (ready.enter ⟨0x80000000, 0⟩ ready.pc), cache)
      else
        let result := cache.instruction ready
        (some (finish ready result.1), result.2)
    else (none, cache)
  else (none, cache)

/-- This refinement models the decode cache only. Both sides use the same
    architectural translation, fetch checks and device effects. -/
theorem DecodeCache.step_matches (cache : DecodeCache) (s : State) :
    (cache.step s).1 = Dcpu.step s := by
  cases active : (s.phase != .halted && s.phase != .fatal) <;>
    cases awake : (s.phase != .waiting || s.board.ip != 0) <;>
    cases irq : (s.ie && s.board.ip != 0) <;>
    simp [DecodeCache.step, Dcpu.step, guard, active, awake, irq, instruction_matches,
      Bind.bind, Option.bind, failure, Alternative.failure]

end Dcpu
