import Dcpu.Machine

namespace Dcpu

private theorem bind_error (f : α → Except ε β) (e : ε) :
    (Except.error e >>= f) = .error e := rfl
private theorem bind_ok (f : α → Except ε β) (x : α) :
    (Except.ok x >>= f) = f x := rfl
private theorem throw_eq (e : ε) : (throw e : Except ε α) = .error e := rfl
private theorem pure_eq (x : α) : (pure x : Except ε α) = .ok x := rfl
private theorem option_failure : (failure : Option Unit) = none := rfl
attribute [local simp] option_failure bind_error bind_ok throw_eq pure_eq

@[simp] theorem zero_reads (s : State) : s.reg 12 = 0 := rfl
@[simp] theorem zero_discards (s : State) (v : Word) : s.setReg 12 v = s := rfl

/-- A preserved or changed state can always be observed through the register port. -/
theorem step_zero {s t : State} (_ : step s = some t) : t.reg 12 = 0 := rfl

theorem kernel_translation (s : State) (k : Access) (va : Word) (hk : s.kernel = true) :
    translate s k va = some ⟨va,false⟩ := by simp [translate,hk]

/-- Every accepted U transaction has a concrete PTE, with the required rights,
    in the directory rooted at the current PTBR; physical classification and
    the actual RAM or device transaction also succeed. -/
theorem user_access_witness (s : State) (k : Access) (va : Word) (width : Nat)
    (v replacement : Word) (out : Word × State) (hu : s.kernel = false)
    (ok : access s k va width v replacement = .ok out) :
    ∃ pte target, va.toNat % width = 0 ∧ leaf s va = some pte ∧ k.accepts pte = true ∧
      classify s k width (fromLeaf pte va) = some target ∧
      perform s k target va width v replacement = .ok out := by
  by_cases align : va.toNat % width = 0
  · cases hl : leaf s va with
    | none => simp [access,authorize,translate,guard,hu,align,hl] at ok
    | some p =>
      by_cases rights : k.accepts p = true
      · cases hc : classify s k width (fromLeaf p va) with
        | none => simp [access,authorize,translate,guard,hu,align,hl,rights,hc] at ok
        | some target =>
          refine ⟨p,target,align,rfl,rights,hc,?_⟩
          simpa [access,authorize,translate,guard,hu,align,hl,rights,hc] using ok
      · simp [access,authorize,translate,guard,hu,align,hl,rights] at ok
  · simp [access,authorize,align] at ok

/-- Protection checks reject physical controller/timer transactions even if
    a user page table grants all available data rights. -/
theorem kernel_mmio_private (s : State) (hu : s.kernel = false) (k : Access)
    (m : Mapping) (n : Nat) (controller : m.pa < 0xffff2000) :
    classify s k n m ≠ some (.device m.pa) := by
  have h : ¬ (0xffff2000 : Word) ≤ m.pa := UInt32.not_le.mpr controller
  simp [classify,hu,h]

/-- Ticks advance the timer independently of the immutable Unix epoch. -/
theorem realtime_epoch_registers (b : Board) (delta : UInt64) (value : Word) :
    (b.input (.tick delta)).realtimeEpoch = b.realtimeEpoch ∧
    b.readPort 0xffff1018 = some (b.realtimeEpoch.toUInt32, b) ∧
    b.readPort 0xffff101c = some ((b.realtimeEpoch >>> 32).toUInt32, b) ∧
    b.writePort 0xffff1018 value = none ∧
    b.writePort 0xffff101c value = none :=
  ⟨rfl, rfl, rfl, rfl, rfl⟩

def precise (s t : State) : Prop :=
  t.regs = s.regs ∧ t.usp = s.usp ∧ t.ksp = s.ksp ∧ t.mem = s.mem ∧
  t.board = s.board ∧ t.asid = s.asid ∧ t.ptbr = s.ptbr

/-- A failed instruction commits precisely its trap context, regardless of the
    stage that detected the failure. The device state includes UART queues,
    disk contents, and timers. -/
theorem user_fault_precise (s : State) (f : Fault) (hu : s.kernel = false)
    (running : s.phase = .running) (noIRQ : (s.ie && s.board.ip != 0) = false)
    (failed : instruction {s with phase := .running, effect := {}} = .error f) :
    ∃ t, step s = some t ∧ precise s t ∧ t.kernel = true ∧ t.ie = false ∧
      t.pc = s.tvec ∧ t.epc = s.pc ∧ t.cause = f.cause ∧ t.badaddr = f.bad := by
  refine ⟨({s with phase := .running, effect := {}} : State).enter f s.pc, ?_, ?_⟩
  · simp [step,guard,running,noIRQ,failed,finish]
  · simp [State.enter,hu,precise]

def sysInsn : Instruction := ⟨0x2c,0,by decide⟩
def eretInsn : Instruction := ⟨0x2f,0,by decide⟩

/-- Arbitrary caller registers, stacks, memory, devices and page tables. The
    handler in this statement performs a context-preserving ERET. -/
theorem sys_eret (s : State) (hu : s.kernel = false) (aligned : (s.pc+4) % 4 = 0) :
    ∃ k t, execute s sysInsn = .ok k ∧ execute k eretInsn = .ok t ∧
      k.kernel = true ∧ k.pc = s.tvec ∧ k.reg 15 = s.ksp ∧
      t.pc = s.pc+4 ∧ t.kernel = false ∧ t.ie = true ∧ precise s t := by
  let k := s.enter ⟨1,0⟩ (s.pc+4)
  let t := {k with pc := s.pc+4, kernel := false, ie := true}
  refine ⟨k,t,?_,?_,?_⟩
  · change (if s.kernel then _ else pure k) = (Except.ok k : Except Fault State)
    simp [hu]
  · change k.restore = .ok t
    cases hi : s.ie <;> simp [State.restore,k,t,State.enter,State.status,flag,hi,hu,aligned] <;> decide
  · simp [k,t,State.enter,State.reg,precise,hu]

def wfiInsn : Instruction := ⟨0x31,0,by decide⟩

/-- WFI retires before waiting and observes the board's masked pending bits. -/
theorem wfi_boundary (s : State) (kernel : s.kernel = true) :
    execute s wfiInsn = .ok {s with
      pc := s.pc + 4,
      phase := if s.board.ip == 0 then .waiting else .running} := by
  simp [execute,wfiInsn,kernel] <;> rfl

theorem waiting_without_pending (s : State) (waiting : s.phase = .waiting) (quiet : s.board.ip = 0) :
    step s = none := by
  simp [step,guard,waiting,quiet]

/-- A pending source wakes WFI even when the CPU masks IRQ delivery. -/
theorem waiting_resume_masked (s : State) (waiting : s.phase = .waiting)
    (masked : s.ie = false) (pending : s.board.ip ≠ 0) :
    let ready : State := {s with phase := .running, effect := {}}
    step s = some (finish ready (instruction ready)) := by
  simp [step,guard,waiting,masked,pending]

/-- The IRQ step saves the original context and has no memory or device effect,
    even if the instruction at the saved address could not be fetched or decoded. -/
theorem irq_preempts_fetch (s : State) (active : s.phase = .running ∨ s.phase = .waiting)
    (enabled : s.ie = true) (pending : s.board.ip ≠ 0) :
    step s = some {s with
      pc := s.tvec, kernel := true, ie := false, phase := .running,
      epc := s.pc, estatus := s.status, cause := 0x80000000, badaddr := 0, effect := {}} := by
  rcases active with phase | phase <;> simp [step,guard,phase,enabled,pending,State.enter,State.status]

/-- A handler that preserves the saved context can return to the original PC,
    mode and stack. The handler must acknowledge the source to prevent re-entry. -/
theorem irq_eret (s : State) (active : s.phase = .running ∨ s.phase = .waiting)
    (enabled : s.ie = true) (pending : s.board.ip ≠ 0) (aligned : s.pc % 4 = 0) :
    ∃ k t, step s = some k ∧ execute k eretInsn = .ok t ∧ k.reg 15 = s.ksp ∧
      t.pc = s.pc ∧ t.kernel = s.kernel ∧ t.ie = true ∧ t.reg 15 = s.reg 15 ∧ precise s t := by
  let k := ({s with phase := .running, effect := {}} : State).enter ⟨0x80000000,0⟩ s.pc
  let t := {k with pc := s.pc, kernel := s.kernel, ie := true}
  refine ⟨k,t,?_,?_,?_⟩
  · simpa [k,State.enter,State.status] using irq_preempts_fetch s active enabled pending
  · change k.restore = .ok t
    cases mode : s.kernel <;> simp [State.restore,k,t,State.enter,State.status,flag,enabled,mode,aligned] <;> decide
  · simp [k,t,State.enter,State.reg,precise]

/-- With no IRQ taking precedence, a synchronous error in K is fatal and
    preserves the interrupted PC and non-trap state. -/
theorem kernel_fault_stops (s : State) (f : Fault) (kernel : s.kernel = true)
    (running : s.phase = .running) (noIRQ : (s.ie && s.board.ip != 0) = false)
    (synchronous : f.cause ≠ 0x80000000)
    (failed : instruction {s with phase := .running, effect := {}} = .error f) :
    step s = some {s with
      phase := .fatal, ie := false, epc := s.pc, estatus := s.status,
      cause := f.cause, badaddr := f.bad, effect := {}} := by
  have taken : step s = some (({s with phase := .running, effect := {}} : State).enter f s.pc) := by
    simp [step,guard,running,noIRQ,failed,finish]
  rw [taken]
  simp [State.enter,State.status,kernel,synchronous]

/-- Every byte outside the physical write interval remains bit-identical. -/
theorem write_outside (m : RAM) (p v n q : Nat) (outside : q < p ∨ p+n ≤ q) :
    (writeBytes m p v n).getD q 0 = m.getD q 0 := by
  induction n generalizing m p v with
  | zero => rfl
  | succ n ih =>
    rw [writeBytes, ih _ _ _ (by omega), Std.TreeMap.getD_insert]
    have ne : compare p q ≠ .eq := by
      intro h
      have eq : p = q := Std.LawfulEqCmp.eq_of_compare (cmp := compare) h
      omega
    simp [ne]

/-- Writes and CAS can only affect bytes in the physically selected range. -/
private theorem perform_frame (s : State) (k : Access) (va v replacement : Word)
    (p : Mapping) (target : Target) (n q : Nat) (out : Word × State)
    (kind : k = .write ∨ k = .cas)
    (hc : classify s k n p = some target) (hp : perform s k target va n v replacement = .ok out)
    (outside : q < p.pa.toNat ∨ p.pa.toNat + n ≤ q) :
    out.2.mem.getD q 0 = s.mem.getD q 0 := by
  unfold classify at hc
  split at hc
  · cases hc
    rcases kind with rfl | rfl
    · simp [perform] at hp; cases hp; exact write_outside _ _ _ _ _ outside
    · by_cases hit : (readBytes s.mem p.pa.toNat n).toUInt32 = v
      · simp [perform,hit] at hp; cases hp; exact write_outside _ _ _ _ _ outside
      · simp [perform,hit] at hp; cases hp; rfl
  · split at hc
    · rename_i device
      cases hc
      rcases kind with rfl | rfl
      · cases hw : s.board.writePort p.pa.toNat v with
        | none => simp [perform,hw] at hp
        | some b => simp [perform,hw] at hp; cases hp; rfl
      · simp at device
    · contradiction

private theorem mapped_address (pte va : Word) :
    (fromLeaf pte va).pa.toNat = pte.toNat / 4096 * 4096 + va.toNat % 4096 := by
  have bound := pte.toNat_lt
  have h : pte.toNat / 4096 * 4096 + va.toNat % 4096 < 2^32 := by omega
  simp [fromLeaf,Nat.toUInt32,UInt32.toNat_ofNat,Nat.mod_eq_of_lt h]

/-- A page allocator's grant set excludes protected page-table, kernel and other
    process frames. Any successful U store or CAS preserves every byte in
    those frames; MMIO devices have no DMA. This model walks current tables
    on every access, as allowed by the TLBI contract. -/
theorem user_frame_isolation (s : State) (k : Access) (va v replacement : Word) (n q : Nat)
    (hu : s.kernel = false) (kind : k = .write ∨ k = .cas)
    (width : n = 1 ∨ n = 2 ∨ n = 4)
    (granted : Nat → Prop)
    (wellFormed : ∀ pte, leaf s va = some pte → k.accepts pte = true → granted (pte.toNat / 4096))
    (privateFrame : ¬ granted (q / 4096))
    (out : Word × State) (ok : access s k va n v replacement = .ok out) :
    out.2.mem.getD q 0 = s.mem.getD q 0 := by
  obtain ⟨pte,target,aligned,hl,rights,hc,hp⟩ := user_access_witness s k va n v replacement out hu ok
  have diff : q / 4096 ≠ pte.toNat / 4096 := fun h => privateFrame (h ▸ wellFormed pte hl rights)
  apply perform_frame s k va v replacement (fromLeaf pte va) target n q out kind hc hp
  rw [mapped_address]
  rcases width with rfl | rfl | rfl <;> omega

/-- For a RAM load the observed value is exactly the bytes of its translated
    frame. Together with the allocation premise this rules out direct reads
    from other processes' private RAM. -/
theorem user_ram_read (s : State) (va p v : Word) (n : Nat) (out : State)
    (hu : s.kernel = false) (isRam : authorize s .read va n = .ok (.ram p))
    (ok : access s .read va n = .ok (v,out)) :
    ∃ pte, leaf s va = some pte ∧ Access.read.accepts pte = true ∧ p = (fromLeaf pte va).pa ∧
      v = (readBytes s.mem p.toNat n).toUInt32 := by
  obtain ⟨pte,target,aligned,hl,rights,hc,_⟩ := user_access_witness s .read va n 0 0 (v,out) hu ok
  refine ⟨pte,hl,rights,?_,?_⟩
  · have ht : target = .ram p := by
      simpa [authorize,translate,guard,hu,aligned,hl,rights,hc] using isRam
    subst target
    unfold classify at hc
    split at hc
    · cases hc; rfl
    · split at hc <;> cases hc
  · simp [access,isRam,perform] at ok
    exact ok.1.symm

/-- The pure transition depends only on prior state and ordered inputs. -/
theorem replay {s t : State} {xs ys : List Event} (hs : s = t) (he : xs = ys) :
    step (inputs s xs) = step (inputs t ys) := by rw [hs,he]

/-- Each input batch is one observed instruction boundary. An idle probe keeps
    the updated board so that later input may wake a waiting processor. -/
def replaySchedule (s : State) (batches : List (List Event)) : State :=
  batches.foldl (fun t batch =>
    let ready := inputs t batch
    (step ready).getD ready) s

theorem replay_resume (s : State) (before after : List (List Event)) :
    replaySchedule s (before ++ after) = replaySchedule (replaySchedule s before) after := by
  simp [replaySchedule,List.foldl_append]

end Dcpu
