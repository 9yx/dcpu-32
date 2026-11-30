import Dcpu.Board

namespace Dcpu

inductive Phase | running | waiting | halted | fatal deriving DecidableEq, Repr, Inhabited
inductive Access | fetch | read | write | cas deriving DecidableEq, Repr, Inhabited

structure Effect where
  tag : Nat := 0
  pa : Word := 0
  width : Nat := 0
  value : Word := 0
  deriving Inhabited, DecidableEq

structure State where
  regs : Vector Word 16 := Vector.replicate 16 0
  pc : Word := 0
  kernel : Bool := true
  ie : Bool := false
  phase : Phase := .running
  tvec : Word := 0
  epc : Word := 0
  estatus : Word := 0
  cause : Word := 0
  badaddr : Word := 0
  ptbr : Word := 0
  asid : Word := 0
  usp : Word := 0
  ksp : Word := 0
  mem : RAM := {}
  board : Board := {}
  effect : Effect := {}
  deriving Inhabited

def State.reg (s : State) (i : Nat) : Word :=
  if i == 12 then 0 else if i == 15 then (if s.kernel then s.ksp else s.usp)
  else s.regs.get (Fin.ofNat 16 i)

def State.setReg (s : State) (i : Nat) (v : Word) : State :=
  if i == 12 then s else if i == 15 then
    (if s.kernel then {s with ksp := v} else {s with usp := v})
  else {s with regs := s.regs.set (i % 16) v (Nat.mod_lt _ (by decide))}

structure Fault where
  cause : Word
  bad : Word
  deriving Inhabited, DecidableEq

def Access.index : Access → Word
  | .fetch => 0 | .read => 1 | .write | .cas => 2

def validUserLeaf (pte : Word) : Bool :=
  let presentUser := pte &&& 0x11 == 0x11
  let reservedOK := pte &&& 0xfe0 == 0
  let r := pte &&& 2 != 0
  let w := pte &&& 4 != 0
  let x := pte &&& 8 != 0
  presentUser && reservedOK && (!w || (r && !x))

def Access.accepts (k : Access) (pte : Word) : Bool :=
  let r := pte &&& 2 != 0
  let w := pte &&& 4 != 0
  let x := pte &&& 8 != 0
  validUserLeaf pte &&
    match k with | .fetch => x | .read => r | .write => w | .cas => r && w

def tableEntry (s : State) (base index : Nat) : Option Word :=
  if base % 4096 == 0 && base + 4096 ≤ s.board.ramBytes then
    some (readBytes s.mem (base + 4*index) 4).toUInt32 else none

def leaf (s : State) (va : Word) : Option Word := do
  let dir ← tableEntry s s.ptbr.toNat (va.toNat / 2^22)
  guard (dir &&& 0xfff == 1)
  tableEntry s (dir &&& 0xfffff000).toNat (va.toNat / 4096 % 1024)

structure Mapping where
  pa : Word
  executable : Bool
  deriving DecidableEq, Inhabited

def fromLeaf (pte va : Word) : Mapping :=
  ⟨(pte.toNat / 4096 * 4096 + va.toNat % 4096).toUInt32, pte &&& 8 != 0⟩

def translate (s : State) (k : Access) (va : Word) : Option Mapping :=
  if s.kernel then some ⟨va,false⟩ else do
    let pte ← leaf s va
    guard (k.accepts pte)
    return fromLeaf pte va

inductive Target | ram (pa : Word) | device (pa : Word) deriving DecidableEq, Repr

def classify (s : State) (k : Access) (width : Nat) (m : Mapping) : Option Target :=
  if m.pa.toNat + width ≤ s.board.ramBytes then some (.ram m.pa)
  else if width == 4 && k != .cas && k != .fetch && !m.executable &&
    (m.pa ≥ 0xffff0000 && m.pa < 0xffff4000) && (s.kernel || m.pa ≥ 0xffff2000) then
    some (.device m.pa)
  else none

def authorize (s : State) (k : Access) (va : Word) (width : Nat) : Except Fault Target := do
  if va.toNat % width != 0 then throw ⟨4+k.index,va⟩
  let some m := translate s k va | throw ⟨7+k.index,va⟩
  let some target := classify s k width m | throw ⟨10+k.index,va⟩
  return target

/-- All effect-producing work follows translation and physical classification.
    An error contains no candidate state, so partial effects cannot be committed. -/
def perform (s : State) (k : Access) (target : Target) (va : Word)
    (width : Nat) (value replacement : Word) : Except Fault (Word × State) := do
  match target with
  | .ram p =>
    let old := (readBytes s.mem p.toNat width).toUInt32
    if k == .write || (k == .cas && old == value) then
      let v := if k == .cas then replacement else value
      let truncated := (v.toNat % 2^(8*width)).toUInt32
      return (old,{s with mem := writeBytes s.mem p.toNat v.toNat width,
                          effect := ⟨1,p,width,truncated⟩})
    return (old,s)
  | .device p =>
    if k == .write then
      let some b := s.board.writePort p.toNat value | throw ⟨12,va⟩
      return (0, {s with board := b, effect := ⟨3,p,width,value⟩})
    let some (v,b) := s.board.readPort p.toNat | throw ⟨11,va⟩
    return (v, {s with board := b, effect := ⟨2,p,width,v⟩})

def access (s : State) (k : Access) (va : Word) (width : Nat)
    (value replacement : Word := 0) : Except Fault (Word × State) := do
  let target ← authorize s k va width
  perform s k target va width value replacement

end Dcpu
