import Dcpu.Machine

open Dcpu

private structure Arguments where
  words : Array Word := #[]
  schedule : Std.TreeMap Nat (Array Event) := {}
  capacity : UInt64 := 0
  readOnly : Bool := false

private def number (s : String) : Except String Nat :=
  match s.toNat? with | some n => .ok n | none => .error ("expected decimal integer: " ++ s)

private def bounded (s : String) (bits : Nat) : Except String Nat := do
  let n ← number s
  if n ≥ 2^bits then throw ("number out of range: " ++ s)
  return n

private def argument (cfg : Arguments) (arg : String) : Except String Arguments := do
  match arg.splitOn ":" with
  | [word] => return {cfg with words := cfg.words.push (← bounded word 32).toUInt32}
  | ["disk",size,mode] =>
    if mode != "ro" && mode != "rw" then throw "disk mode must be ro or rw"
    return {cfg with capacity := (← bounded size 64).toUInt64, readOnly := mode == "ro"}
  | [when,kind,value] =>
    let atStep ← number when
    let event ← match kind with
      | "rx" => (bounded value 8).map (fun v => Event.rx v.toUInt8)
      | "tick" => (bounded value 64).map (fun v => Event.tick v.toUInt64)
      | _ => throw ("unknown event: " ++ kind)
    return {cfg with schedule := cfg.schedule.insert atStep ((cfg.schedule.getD atStep #[]).push event)}
  | _ => throw ("bad argument: " ++ arg)

private def row (s : State) : String :=
  let phase := match s.phase with | .running => 0 | .waiting => 1 | .halted => 2 | .fatal => 3
  let e := s.effect
  let fields := [s.pc, flag s.kernel, flag s.ie, phase] ++ (List.range 16).map s.reg ++
    [s.tvec,s.epc,s.estatus,s.cause,s.badaddr,s.ptbr,s.asid,s.usp,s.board.ip,s.ksp,
     e.tag.toUInt32,e.pa,e.width.toUInt32,e.value]
  String.intercalate " " (fields.map toString)

def main (args : List String) : IO UInt32 := do
  let budget::rest := args | throw (IO.userError "trace STEPS WORD... [N:tick:US | N:rx:BYTE | disk:SECTORS:rw|ro]...")
  let count ← IO.ofExcept (number budget)
  let cfg ← IO.ofExcept (rest.foldlM argument {})
  if cfg.words.size * 4 > 0x4000000 then throw (IO.userError "image exceeds 64 MiB RAM")
  let reset := boot cfg.words.toList
  let mut s := {reset with board := {reset.board with capacity := cfg.capacity, readOnly := cfg.readOnly}}
  for n in [0:count] do
    s := inputs s (cfg.schedule.getD n #[]).toList
    let some t := step s | break
    IO.println (row t)
    s := t
  return 0
