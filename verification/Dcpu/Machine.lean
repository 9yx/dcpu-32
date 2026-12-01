import Dcpu.Memory

namespace Dcpu

def State.status (s : State) : Word := flag s.ie + 2 * flag s.kernel

def State.enter (s : State) (f : Fault) (resume : Word) : State :=
  let fatal := s.kernel && f.cause != 0x80000000
  {s with epc := resume, estatus := s.status, cause := f.cause, badaddr := f.bad,
          kernel := true, ie := false, pc := if fatal then s.pc else s.tvec,
          phase := if fatal then .fatal else .running}

def State.restore (s : State) : Except Fault State := do
  if s.epc % 4 != 0 then throw ⟨4,s.epc⟩
  let kernel := s.estatus &&& 2 != 0
  return {s with pc := s.epc, kernel, ie := !kernel || s.estatus &&& 1 != 0}

def State.getCsr (s : State) : Nat → Option Word
  | 0 => some s.status | 1 => some s.tvec | 2 => some s.epc | 3 => some s.estatus
  | 4 => some s.cause | 5 => some s.badaddr | 6 => some s.ptbr | 7 => some s.asid
  | 8 => some s.usp | 9 => some s.board.ip | 10 => some s.ksp | _ => none

def State.putCsr (s : State) (id : Nat) (v : Word) : Option State := do
  match id with
  | 0 => guard (v ≤ 3); return {s with ie := v &&& 1 != 0}
  | 1 => guard (v % 4 == 0); return {s with tvec := v}
  | 2 => return {s with epc := v}
  | 3 => guard (v ≤ 3); return {s with estatus := v}
  | 6 => guard (v % 4096 == 0); return {s with ptbr := v}
  | 7 => guard (v ≤ 65535); return {s with asid := v}
  | 8 => return {s with usp := v}
  | 10 => return {s with ksp := v}
  | _ => none

def branch (op : Nat) (v x : Word) : Bool :=
  match op with
  | 0x20 => v == x | 0x21 => v != x | 0x22 => v < x | 0x23 => v ≥ x
  | 0x24 => signed v < signed x | _ => signed v ≥ signed x

def execute (s : State) (i : Instruction) : Except Fault State := do
  let op := i.op.val
  let p := i.payload.val
  let d := p / 4194304
  let a := p / 262144 % 16
  let b := p / 16384 % 16
  let imm := p % 262144
  let x := s.reg a
  let y := s.reg b
  let v := s.reg d
  let ea := x + sx 18 imm
  let n := s.pc+4
  let next := {s with pc := n}
  if op ≥ 0x2d && !s.kernel then throw ⟨3,encode i⟩
  if 1 ≤ op && op ≤ 0x11 then return next.setReg d (alu op x y)
  if 0x18 ≤ op && op ≤ 0x1f then
    let width := match op with | 0x18 | 0x19 | 0x1d => 1 | 0x1a | 0x1b | 0x1e => 2 | _ => 4
    if op ≥ 0x1d then
      let (_, s') ← access next .write ea width v
      return s'
    let (r,s') ← access next .read ea width
    let signedLoad := op == 0x19 || op == 0x1b
    return s'.setReg d (if signedLoad then sx (width*8) r.toNat else r)
  if 0x20 ≤ op && op ≤ 0x25 then
    return {s with pc := if branch op v x then relativeTarget s.pc 18 imm else n}
  match op with
  | 0 | 0x2a | 0x2b | 0x30 => return next
  | 0x12 => return next.setReg d ea
  | 0x13 => return next.setReg d (x &&& imm.toUInt32)
  | 0x14 => return next.setReg d (x ||| imm.toUInt32)
  | 0x15 => return next.setReg d (x ^^^ imm.toUInt32)
  | 0x16 => return next.setReg d ((p%4194304).toUInt32 <<< 10)
  | 0x17 => return next.setReg d (s.pc + ((p%4194304).toUInt32 <<< 10))
  | 0x26 => return {s with pc := relativeTarget s.pc 26 p}
  | 0x27 => return {s.setReg 14 n with pc := relativeTarget s.pc 26 p}
  | 0x28 =>
    if ea % 4 != 0 then throw ⟨4,ea⟩
    return {s.setReg d n with pc := ea}
  | 0x29 =>
    let (old,s') ← access next .cas x 4 v y
    return s'.setReg d old
  | 0x2c =>
    if s.kernel then throw ⟨2,encode i⟩
    return s.enter ⟨1,0⟩ n
  | 0x2d =>
    let some r := s.getCsr imm | throw ⟨2,encode i⟩
    return next.setReg d r
  | 0x2e =>
    let some s' := next.putCsr imm v | throw ⟨2,encode i⟩
    return s'
  | 0x2f => s.restore
  | 0x31 => return {next with phase := if s.board.ip == 0 then .waiting else .running}
  | 0x32 => return {next with phase := .halted}
  | _ => throw ⟨2,encode i⟩

def instruction (s : State) : Except Fault State := do
  let (w,_) ← access s .fetch s.pc 4
  let some i := decode w | throw ⟨2,w⟩
  execute s i

def finish (s : State) : Except Fault State → State
  | .error f => s.enter f s.pc
  | .ok t => t

/-- Advances one architectural step; none is an idle probe. Inputs have
    already been applied at this boundary. -/
def step (s : State) : Option State := do
  guard (s.phase != .halted && s.phase != .fatal)
  guard (s.phase != .waiting || s.board.ip != 0)
  let s := {s with phase := .running, effect := {}}
  if s.ie && s.board.ip != 0 then return s.enter ⟨0x80000000,0⟩ s.pc
  return finish s (instruction s)

def inputs (s : State) (events : List Event) : State :=
  {s with board := events.foldl Board.input s.board}

def boot (words : List Word) : State :=
  let (_,m) := words.foldl (fun (p,m) v => (p+4,writeBytes m p v.toNat 4)) (0,({} : RAM))
  {mem := m}

end Dcpu
