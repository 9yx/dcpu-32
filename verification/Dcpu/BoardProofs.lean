import Dcpu.Proofs
import Std.Tactic.BVDecide

namespace Dcpu

/-- Each modeled source contributes only its own bit to the masked request. -/
theorem irq_pending_by_source (b : Board) :
    b.ip &&& 1 = flag b.timerPending &&& b.mask ∧
    b.ip &&& 2 = (2 * flag (b.uartIE && (!b.rx.isEmpty || b.overrun))) &&& b.mask ∧
    b.ip &&& 4 = (4 * flag (b.diskIE && b.done)) &&& b.mask := by
  unfold Board.ip Board.raw
  generalize (b.uartIE && (!b.rx.isEmpty || b.overrun)) = uart
  generalize (b.diskIE && b.done) = disk
  generalize b.timerPending = timer
  generalize b.mask = mask
  unfold flag
  bv_decide

/-- Writing the interrupt mask changes delivery while preserving all device state. -/
theorem irq_write_mask (b : Board) (mask : Word) (valid : mask ≤ 7) :
    b.writePort 0xffff000c mask = some { b with mask := mask } := by
  simp [Board.writePort, guard, valid]

/-- An ACK may clear any combination of latched requests, regardless of the mask.
    UART receive bytes and the disk result remain available. -/
theorem irq_ack_selected (b : Board) (ack : Word) (valid : ack ≤ 7) :
    b.writePort 0xffff0014 ack =
      some { b with
        timerPending := b.timerPending && (ack &&& 1 == 0)
        overrun := b.overrun && (ack &&& 2 == 0)
        done := b.done && (ack &&& 4 == 0) } := by
  simp [Board.writePort, guard, valid]

/-- Timer ticks and received bytes update disjoint device state, including on RX overflow. -/
theorem timer_uart_input_commute (b : Board) (delta : UInt64) (byte : UInt8) :
    (b.input (.tick delta)).input (.rx byte) = (b.input (.rx byte)).input (.tick delta) := by
  by_cases full : b.rx.length ≥ 256 <;> simp [Board.input, full]

/-- At one instruction boundary, an adjacent tick and receive can exchange positions
    inside any event batch without changing the state the CPU observes. -/
theorem input_batch_timer_uart_commute (s : State) (before after : List Event)
    (delta : UInt64) (byte : UInt8) :
    inputs s (before ++ .tick delta :: .rx byte :: after) =
      inputs s (before ++ .rx byte :: .tick delta :: after) := by
  simp only [inputs, List.foldl_append, List.foldl_cons, timer_uart_input_commute]

/-- Reception appends a byte below capacity and preserves the whole FIFO on overflow. -/
theorem uart_receive (b : Board) (byte : UInt8) :
    b.input (.rx byte) =
      if b.rx.length < 256 then { b with rx := b.rx ++ [byte] }
      else { b with overrun := true } := by
  by_cases room : b.rx.length < 256
  · simp [Board.input, room, Nat.not_le.mpr room]
  · simp [Board.input, room, Nat.le_of_not_gt room]

/-- Every reception preserves the hardware limit when the initial queue fits. -/
theorem uart_receive_bounded (b : Board) (byte : UInt8) (fits : b.rx.length ≤ 256) :
    (b.input (.rx byte)).rx.length ≤ 256 := by
  rw [uart_receive]
  split
  · simp
    omega
  · exact fits

/-- Reading RX_DATA consumes the head only and distinguishes an empty queue from 0xff. -/
theorem uart_read_data (b : Board) :
    b.readPort 0xffff2000 =
      match b.rx with
      | [] => some (0xffffffff, b)
      | byte :: rest => some (byte.toUInt32, { b with rx := rest }) := by
  rfl

/-- Both ways of acknowledging only the UART clear overrun without consuming input. -/
theorem uart_acknowledge (b : Board) :
    b.writePort 0xffff0014 2 = some { b with overrun := false } ∧
    b.writePort 0xffff2010 1 = some { b with overrun := false } := by
  simp [Board.writePort, guard, show (2 : Word) &&& 1 = 0 by decide,
    show (2 : Word) &&& 4 = 0 by decide]

/-- A tick before the deadline subtracts elapsed time without changing IRQ state. -/
theorem timer_tick_before_deadline (b : Board) (delta : UInt64) (before : delta < b.remaining) :
    b.input (.tick delta) = { b with now := b.now + delta, remaining := b.remaining - delta } := by
  simp [Board.input, UInt64.not_le.mpr before]

/-- At or after a nonzero deadline, the countdown stops and raises the request. -/
theorem timer_tick_at_deadline (b : Board) (delta : UInt64) (armed : b.remaining ≠ 0)
    (reached : b.remaining ≤ delta) :
    b.input (.tick delta) = { b with now := b.now + delta, remaining := 0, timerPending := true } := by
  simp [Board.input, reached, armed]

/-- A latched timer request survives further ticks until a guest operation clears it. -/
theorem timer_tick_keeps_pending (b : Board) (delta : UInt64) (pending : b.timerPending = true) :
    (b.input (.tick delta)).timerPending = true := by
  simp [Board.input, pending]

private theorem timer_countdown_coalesces (remaining first second : UInt64)
    (fits : first ≤ first + second) :
    let afterFirst := if remaining ≤ first then 0 else remaining - first
    (if afterFirst ≤ second then 0 else afterFirst - second) =
      (if remaining ≤ first + second then 0 else remaining - (first + second)) ∧
    ((remaining != 0 && remaining ≤ first) || (afterFirst != 0 && afterFirst ≤ second)) =
      (remaining != 0 && remaining ≤ first + second) := by
  simp only [bne]
  bv_decide

/-- Adjacent timer events are equivalent to one tick when the elapsed sum
    fits in UInt64. The clock itself may wrap during either execution. -/
theorem timer_ticks_coalesce (b : Board) (first second : UInt64)
    (fits : first ≤ first + second) :
    (b.input (.tick first)).input (.tick second) = b.input (.tick (first + second)) := by
  obtain ⟨remaining, expired⟩ := timer_countdown_coalesces b.remaining first second fits
  simp only [Board.input]
  erw [UInt64.add_assoc, remaining, Bool.or_assoc, expired]

/-- Acknowledgement preserves an armed countdown. Cancellation clears both fields. -/
theorem timer_acknowledge_and_cancel (b : Board) :
    b.writePort 0xffff1010 3 = some { b with timerPending := false } ∧
    b.writePort 0xffff0014 1 = some { b with timerPending := false } ∧
    b.writePort 0xffff1010 2 = some { b with remaining := 0, timerPending := false } := by
  simp [Board.writePort, guard,
    show (1 : Word) &&& 2 = 0 by decide, show (1 : Word) &&& 4 = 0 by decide]

/-- The high word read after any one elapsed interval belongs to the latched low word. -/
theorem timer_snapshot_survives_tick (b : Board) (delta : UInt64) :
    ∃ latched, b.readPort 0xffff1000 = some (b.now.toUInt32, latched) ∧
      (latched.input (.tick delta)).readPort 0xffff1004 =
        some ((b.now >>> 32).toUInt32, latched.input (.tick delta)) := by
  exact ⟨{ b with snapshot := (b.now >>> 32).toUInt32 }, rfl, rfl⟩

private abbrev DiskWords := Std.TreeMap Nat Word

private def storeWord (next : Nat × DiskWords) (word : Word) : Nat × DiskWords :=
  (next.1 + 1, next.2.insert next.1 word)

private theorem store_outside (words : List Word) (base : Nat) (disk : DiskWords) (key : Nat)
    (outside : key < base ∨ base + words.length ≤ key) :
    (words.foldl storeWord (base, disk)).2[key]? = disk[key]? := by
  induction words generalizing base disk with
  | nil => rfl
  | cons word tail ih =>
    change (tail.foldl storeWord (base + 1, disk.insert base word)).2[key]? = disk[key]?
    simp only [List.length_cons] at outside
    rw [ih (base + 1) (disk.insert base word) (by omega)]
    have distinct : base ≠ key := by omega
    simp [Std.TreeMap.getElem?_insert, distinct]

private theorem store_inside (words : List Word) (base : Nat) (disk : DiskWords) (index : Nat)
    (inside : index < words.length) :
    (words.foldl storeWord (base, disk)).2[base + index]? = words[index]? := by
  induction words generalizing base disk index with
  | nil => simp at inside
  | cons word tail ih =>
    cases index with
    | zero =>
      change (tail.foldl storeWord (base + 1, disk.insert base word)).2[base]? = some word
      rw [store_outside tail (base + 1) (disk.insert base word) base (Or.inl (by omega))]
      simp
    | succ index =>
      have valid : index < tail.length := by simpa only [List.length_cons, Nat.succ_lt_succ_iff] using inside
      change (tail.foldl storeWord (base + 1, disk.insert base word)).2[base + (index + 1)]? = tail[index]?
      rw [show base + (index + 1) = (base + 1) + index by omega]
      exact ih (base + 1) (disk.insert base word) index valid

private theorem lba_low_write_halves (old : UInt64) (value : Word) :
    let lba := ((old >>> 32) <<< 32) ||| value.toUInt64
    lba.toUInt32 = value ∧ (lba >>> 32).toUInt32 = (old >>> 32).toUInt32 := by
  bv_decide

private theorem lba_high_write_halves (old : UInt64) (value : Word) :
    let lba := (value.toUInt64 <<< 32) ||| old.toUInt32.toUInt64
    lba.toUInt32 = old.toUInt32 ∧ (lba >>> 32).toUInt32 = value := by
  bv_decide

/-- Writing LBA_LO replaces exactly the low word reported by the two LBA ports. -/
theorem pio_lba_low_write (b : Board) (value : Word) :
    ∃ next, b.writePort 0xffff3004 value = some next ∧
      next.readPort 0xffff3004 = some (value, next) ∧
      next.readPort 0xffff3020 = some ((b.lba >>> 32).toUInt32, next) := by
  let next := { b with lba := ((b.lba >>> 32) <<< 32) ||| value.toUInt64 }
  obtain ⟨low, high⟩ := lba_low_write_halves b.lba value
  exact ⟨next, rfl, congrArg (fun word => some (word, next)) low,
    congrArg (fun word => some (word, next)) high⟩

/-- Writing LBA_HI replaces exactly the high word reported by the two LBA ports. -/
theorem pio_lba_high_write (b : Board) (value : Word) :
    ∃ next, b.writePort 0xffff3020 value = some next ∧
      next.readPort 0xffff3004 = some (b.lba.toUInt32, next) ∧
      next.readPort 0xffff3020 = some (value, next) := by
  let next := { b with lba := (value.toUInt64 <<< 32) ||| b.lba.toUInt32.toUInt64 }
  obtain ⟨low, high⟩ := lba_high_write_halves b.lba value
  exact ⟨next, rfl, congrArg (fun word => some (word, next)) low,
    congrArg (fun word => some (word, next)) high⟩

/-- A new command is rejected while the previous result awaits acknowledgement. -/
theorem pio_rejects_command_while_done (b : Board) (command : Word) (done : b.done = true) :
    b.writePort 0xffff3008 command = none := by
  simp [Board.writePort, Board.diskCommand, guard, done]

/-- A kernel STW to a busy DISK_CMD faults at the original PC with no bus effect.
    The fetch hypothesis names the decoded instruction and excludes fetch faults. -/
theorem step_pio_busy_store (s fetched : State) (word : Word) (insn : Instruction)
    (kernel : s.kernel = true) (running : s.phase = .running)
    (noIRQ : (s.ie && s.board.ip != 0) = false)
    (done : s.board.done = true) (ramLimit : s.board.ramBytes < 0xffff300c)
    (fetch : access {s with phase := .running, effect := {}} .fetch s.pc 4 =
      .ok (word, fetched))
    (decoded : decode word = some insn) (store : insn.op.val = 0x1f)
    (address : s.reg (insn.payload.val / 262144 % 16) +
      sx 18 (insn.payload.val % 262144) = 0xffff3008) :
    step s = some {s with
      phase := .fatal, ie := false, epc := s.pc, estatus := s.status,
      cause := 12, badaddr := 0xffff3008, effect := {}} := by
  apply kernel_fault_stops s ⟨12, 0xffff3008⟩ kernel running noIRQ (by decide)
  have rejected (value : Word) : s.board.writePort 0xffff3008 value = none :=
    pio_rejects_command_while_done s.board value done
  have outside : ¬ (0xffff3008 : Word).toNat + 4 ≤ s.board.ramBytes := by
    exact Nat.not_le.mpr ramLimit
  let current : State := { s with phase := .running, effect := {} }
  let next : State := { current with pc := current.pc + 4 }
  have decodedStore : instruction current = execute current insn := by
    have bindOk (f : Word × State → Except Fault State) :
        (Except.ok (word, fetched) >>= f) = f (word, fetched) := rfl
    have readInstruction : access current .fetch current.pc 4 = .ok (word, fetched) := fetch
    simp only [instruction, readInstruction, bindOk, decoded]
  change instruction current = _
  rw [decodedStore]
  have executes : execute current insn = (do
      let (_, result) ← access next .write 0xffff3008 4 (s.reg (insn.payload.val / 4194304))
      return result) := by
    have effectiveAddress : current.reg (insn.payload.val / 262144 % 16) +
        sx 18 (insn.payload.val % 262144) = 0xffff3008 := address
    simp [execute, store, effectiveAddress, next]
    rfl
  rw [executes]
  have target : authorize next .write 0xffff3008 4 = .ok (.device 0xffff3008) := by
    have nextKernel : next.kernel = true := kernel
    have nextOutside : ¬ 0xffff300c ≤ next.board.ramBytes := outside
    simp [authorize, translate, classify, nextKernel, nextOutside] <;> rfl
  have failed : access next .write 0xffff3008 4 (s.reg (insn.payload.val / 4194304)) =
      .error ⟨12, 0xffff3008⟩ := by
    unfold access
    rw [target]
    change perform next .write (.device 0xffff3008) 0xffff3008 4
        (s.reg (insn.payload.val / 4194304)) 0 = _
    have nextRejected (value : Word) : next.board.writePort 0xffff3008 value = none := rejected value
    simp [perform, nextRejected]
    rfl
  rw [failed]
  rfl

/-- An empty slot reports no media even when the LBA or backing-store state is invalid. -/
theorem pio_missing_media (b : Board) (idle : b.done = false) (empty : b.capacity = 0)
    (command : Word) (valid : command = 1 ∨ command = 2 ∨ command = 3) :
    b.writePort 0xffff3008 command = some { b with done := true, result := 1 } := by
  rcases valid with rfl | rfl | rfl <;> simp [Board.writePort, Board.diskCommand, guard, idle, empty]

/-- For READ or WRITE, the range error precedes write protection and I/O errors. -/
theorem pio_out_of_range (b : Board) (idle : b.done = false) (media : b.capacity ≠ 0)
    (outside : b.capacity ≤ b.lba) (command : Word) (transfer : command = 1 ∨ command = 2) :
    b.writePort 0xffff3008 command = some { b with done := true, result := 2 } := by
  rcases transfer with rfl | rfl <;> simp [Board.writePort, Board.diskCommand, guard, idle, media, outside]

/-- FLUSH uses the backing store result and leaves the aperture and disk words intact. -/
theorem pio_flush (b : Board) (idle : b.done = false) (media : b.capacity ≠ 0) :
    b.writePort 0xffff3008 3 = some { b with
      done := true, result := if b.ioFailure then 4 else 0 } := by
  cases failure : b.ioFailure <;> simp [Board.writePort, Board.diskCommand, guard, idle, media, failure]

/-- A backing-store failure completes an otherwise valid command without modifying
    the aperture, the stored words, or any of the other device state. -/
theorem pio_backing_failure (b : Board) (idle : b.done = false) (media : b.capacity ≠ 0)
    (failure : b.ioFailure = true) (command : Word)
    (eligible : (command = 1 ∧ b.lba < b.capacity) ∨
      (command = 2 ∧ b.lba < b.capacity ∧ b.readOnly = false) ∨ command = 3) :
    b.writePort 0xffff3008 command = some { b with done := true, result := 4 } := by
  rcases eligible with ⟨rfl, inRange⟩ | ⟨rfl, inRange, writable⟩ | rfl
  · simp [Board.writePort, Board.diskCommand, guard, idle, media, UInt64.not_le.mpr inRange, failure]
  · simp [Board.writePort, Board.diskCommand, guard, idle, media, UInt64.not_le.mpr inRange,
      writable, failure]
  · simp [pio_flush b idle media, failure]

/-- Both acknowledgements clear DONE and retain the result, LBA and aperture. -/
theorem pio_acknowledge (b : Board) :
    b.writePort 0xffff3018 1 = some { b with done := false } ∧
    b.writePort 0xffff0014 4 = some { b with done := false } := by
  simp [Board.writePort, guard, show (4 : Word) &&& 1 = 0 by decide,
    show (4 : Word) &&& 2 = 0 by decide]

/-- An accepted command with a failed backing operation raises the disk request
    according to its enable and IRQ mask. Local ACK clears that request and keeps
    the failure result and all other state, including the other IRQ sources. -/
theorem pio_backing_failure_irq (b : Board) (idle : b.done = false) (media : b.capacity ≠ 0)
    (failure : b.ioFailure = true) (command : Word)
    (eligible : (command = 1 ∧ b.lba < b.capacity) ∨
      (command = 2 ∧ b.lba < b.capacity ∧ b.readOnly = false) ∨ command = 3) :
    ∃ completed acknowledged,
      b.writePort 0xffff3008 command = some completed ∧
      completed.readPort 0xffff3010 = some (4, completed) ∧
      completed.ip &&& 4 = (4 * flag b.diskIE) &&& b.mask ∧
      completed.writePort 0xffff3018 1 = some acknowledged ∧
      acknowledged = { b with result := 4 } ∧
      acknowledged.ip &&& 4 = 0 ∧ acknowledged.readPort 0xffff3010 = some (4, acknowledged) := by
  let completed := { b with done := true, result := 4 }
  let acknowledged := { b with result := 4 }
  refine ⟨completed, acknowledged, pio_backing_failure b idle media failure command eligible,
    rfl, ?_, ?_, rfl, ?_, rfl⟩
  · simpa [completed] using (irq_pending_by_source completed).2.2
  · simpa [completed, acknowledged, idle] using (pio_acknowledge completed).1
  · simpa [acknowledged, idle, flag] using (irq_pending_by_source acknowledged).2.2

/-- An idle read-only disk rejects WRITE without changing any other device state. -/
theorem pio_read_only_write (b : Board) (idle : b.done = false)
    (media : b.capacity ≠ 0) (inRange : b.lba < b.capacity) (readonly : b.readOnly = true) :
    b.writePort 0xffff3008 2 = some { b with done := true, result := 3 } := by
  simp [Board.writePort, Board.diskCommand, guard, idle, media, UInt64.not_le.mpr inRange, readonly]

/-- A read copies exactly the selected sector into the aperture. Sparse disk words read as zero. -/
theorem pio_read_sector (b : Board) (idle : b.done = false) (media : b.capacity ≠ 0)
    (inRange : b.lba < b.capacity) (healthy : b.ioFailure = false) :
    b.writePort 0xffff3008 1 = some { b with
      done := true, result := 0,
      window := Array.ofFn (fun i : Fin 128 => b.disk.getD (b.lba.toNat * 128 + i.val) 0) } := by
  simp [Board.writePort, Board.diskCommand, guard, idle, media, UInt64.not_le.mpr inRange, healthy]

private theorem pio_write_model (b : Board) (idle : b.done = false) (media : b.capacity ≠ 0)
    (inRange : b.lba < b.capacity) (writable : b.readOnly = false) (healthy : b.ioFailure = false) :
    b.writePort 0xffff3008 2 = some { b with
      done := true, result := 0,
      disk := (b.window.foldl storeWord (b.lba.toNat * 128, b.disk)).2 } := by
  simp [Board.writePort, Board.diskCommand, guard, idle, media, UInt64.not_le.mpr inRange, writable, healthy]
  rfl

/-- A successful write publishes every aperture word at the selected sector and
    preserves all sparse-map lookups outside the sector. -/
theorem pio_write_sector (b out : Board) (idle : b.done = false) (media : b.capacity ≠ 0)
    (inRange : b.lba < b.capacity) (writable : b.readOnly = false) (healthy : b.ioFailure = false)
    (aperture : b.window.size = 128) (ok : b.writePort 0xffff3008 2 = some out) :
    out.done = true ∧ out.result = 0 ∧ out.window = b.window ∧
      (∀ i, i < 128 → out.disk[b.lba.toNat * 128 + i]? = b.window[i]?) ∧
      (∀ key, key < b.lba.toNat * 128 ∨ b.lba.toNat * 128 + 128 ≤ key → out.disk[key]? = b.disk[key]?) := by
  rw [pio_write_model b idle media inRange writable healthy] at ok
  have published := Option.some.inj ok
  subst out
  refine ⟨rfl, rfl, rfl, ?_, ?_⟩
  · intro index inside
    change (b.window.foldl storeWord (b.lba.toNat * 128, b.disk)).2[b.lba.toNat * 128 + index]? = b.window[index]?
    rw [← Array.foldl_toList]
    have valid : index < b.window.toList.length := by simpa [aperture] using inside
    simpa using store_inside b.window.toList (b.lba.toNat * 128) b.disk index valid
  · intro key outside
    change (b.window.foldl storeWord (b.lba.toNat * 128, b.disk)).2[key]? = b.disk[key]?
    rw [← Array.foldl_toList]
    apply store_outside
    simpa [aperture] using outside

end Dcpu
