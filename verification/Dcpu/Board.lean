import Dcpu.Isa

namespace Dcpu

def readBytes (m : RAM) (p : Nat) : Nat → Nat
  | 0 => 0
  | n+1 => (m.getD p 0).toNat + 256 * readBytes m (p+1) n

def writeBytes (m : RAM) (p value : Nat) : Nat → RAM
  | 0 => m
  | n+1 => writeBytes (m.insert p value.toUInt8) (p+1) (value/256) n

structure Board where
  ramBytes : Nat := 0x4000000
  now : UInt64 := 0
  realtimeEpoch : UInt64 := 0
  snapshot : Word := 0
  delayLo : Word := 0
  delayHi : Word := 0
  remaining : UInt64 := 0
  timerPending : Bool := false
  mask : Word := 0
  rx : List UInt8 := []
  tx : Array UInt8 := #[]
  overrun : Bool := false
  uartIE : Bool := false
  capacity : UInt64 := 0
  readOnly : Bool := false
  ioFailure : Bool := false
  disk : Std.TreeMap Nat Word := {}
  window : Array Word := Array.replicate 128 0
  lba : UInt64 := 0
  done : Bool := false
  result : Word := 0
  diskIE : Bool := false
  deriving Inhabited

def Board.raw (b : Board) : Word :=
  flag b.timerPending + 2 * flag (b.uartIE && (!b.rx.isEmpty || b.overrun)) + 4 * flag (b.diskIE && b.done)

def Board.ip (b : Board) := b.raw &&& b.mask

inductive Event
  | tick (microseconds : UInt64)
  | rx (byte : UInt8)
  deriving Inhabited

def Board.input (b : Board) : Event → Board
  | .tick d =>
    { b with now := b.now+d, remaining := if d ≥ b.remaining then 0 else b.remaining-d,
             timerPending := b.timerPending || (b.remaining != 0 && d ≥ b.remaining) }
  | .rx v => if b.rx.length ≥ 256 then { b with overrun := true } else { b with rx := b.rx ++ [v] }

def Board.readPort (b : Board) (p : Nat) : Option (Word × Board) :=
  match p with
  | 0xffff0000 => some (1,b)
  | 0xffff0004 => some (b.ramBytes.toUInt32,b)
  | 0xffff0008 => some (b.raw,b)
  | 0xffff000c => some (b.mask,b)
  | 0xffff0010 => some (b.ip,b)
  | 0xffff1000 => some (b.now.toUInt32, { b with snapshot := (b.now >>> 32).toUInt32 })
  | 0xffff1004 => some (b.snapshot,b)
  | 0xffff1008 => some (b.delayLo,b)
  | 0xffff100c => some (b.delayHi,b)
  | 0xffff1014 => some (flag (b.remaining != 0) + 2 * flag b.timerPending,b)
  | 0xffff1018 => some (b.realtimeEpoch.toUInt32,b)
  | 0xffff101c => some ((b.realtimeEpoch >>> 32).toUInt32,b)
  | 0xffff2000 =>
    match b.rx with
    | [] => some (0xffffffff,b)
    | h::t => some (h.toUInt32, { b with rx := t })
  | 0xffff2008 => some (flag (!b.rx.isEmpty) + 2 + 4 * flag b.overrun,b)
  | 0xffff200c => some (flag b.uartIE,b)
  | 0xffff3000 => some (b.capacity.toUInt32,b)
  | 0xffff3004 => some (b.lba.toUInt32,b)
  | 0xffff300c => some (flag (b.capacity != 0) + 2 * flag (b.capacity != 0 && b.readOnly) + 4 * flag b.done,b)
  | 0xffff3010 => some (b.result,b)
  | 0xffff3014 => some (flag b.diskIE,b)
  | 0xffff301c => some ((b.capacity >>> 32).toUInt32,b)
  | 0xffff3020 => some ((b.lba >>> 32).toUInt32,b)
  | _ =>
    if 0xffff3200 ≤ p && p ≤ 0xffff33fc && p % 4 == 0 then
      some (b.window[(p-0xffff3200)/4]?.getD 0,b)
    else none

def Board.diskCommand (b : Board) (v : Word) : Option Board := do
  guard (!b.done && (v == 1 || v == 2 || v == 3))
  let code : Word := if b.capacity == 0 then 1 else if v != 3 && b.lba ≥ b.capacity then 2
    else if v == 2 && b.readOnly then 3 else if b.ioFailure then 4 else 0
  let b := { b with done := true, result := code }
  if code != 0 || v == 3 then return b
  let base := b.lba.toNat * 128
  if v == 1 then
    return { b with window := Array.ofFn (fun i : Fin 128 => b.disk.getD (base + i.val) 0) }
  return { b with disk := b.window.foldl (init := (base,b.disk)) (fun (i,m) w => (i+1,m.insert i w)) |>.2 }

def Board.writePort (b : Board) (p : Nat) (v : Word) : Option Board := do
  match p with
  | 0xffff000c => guard (v ≤ 7); return { b with mask := v }
  | 0xffff0014 =>
    guard (v ≤ 7)
    return { b with timerPending := b.timerPending && v &&& 1 == 0,
                    overrun := b.overrun && v &&& 2 == 0, done := b.done && v &&& 4 == 0 }
  | 0xffff1008 => return { b with delayLo := v }
  | 0xffff100c => return { b with delayHi := v }
  | 0xffff1010 =>
    match v with
    | 1 => let d := (b.delayHi.toUInt64 <<< 32) ||| b.delayLo.toUInt64
           return { b with remaining := d, timerPending := d == 0 }
    | 2 => return { b with remaining := 0, timerPending := false }
    | 3 => return { b with timerPending := false }
    | _ => none
  | 0xffff2004 => guard (v ≤ 255); return { b with tx := b.tx.push v.toUInt8 }
  | 0xffff200c => guard (v ≤ 1); return { b with uartIE := v == 1 }
  | 0xffff2010 => guard (v ≤ 1); return { b with overrun := b.overrun && v == 0 }
  | 0xffff3004 => return { b with lba := ((b.lba >>> 32) <<< 32) ||| v.toUInt64 }
  | 0xffff3020 => return { b with lba := (v.toUInt64 <<< 32) ||| b.lba.toUInt32.toUInt64 }
  | 0xffff3008 => b.diskCommand v
  | 0xffff3014 => guard (v ≤ 1); return { b with diskIE := v == 1 }
  | 0xffff3018 => guard (v ≤ 1); return { b with done := b.done && v == 0 }
  | _ =>
    guard (0xffff3200 ≤ p && p ≤ 0xffff33fc && p % 4 == 0)
    return { b with window := b.window.setIfInBounds ((p-0xffff3200)/4) v }

end Dcpu
