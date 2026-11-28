import Dcpu.Machine

namespace Dcpu.Conformance

private def load (s : State) (address word : Nat) : State :=
  {s with mem := writeBytes s.mem address word 4}

private def user (word : Nat) : State :=
  let s : State := {kernel := false, ie := true, pc := 0x400000, tvec := 0x100,
                     ptbr := 0x1000, asid := 7, usp := 0xfffffff1, ksp := 0x9000}
  [(0x1004,0x2001),(0x2000,0x301b),(0x2004,0x4013),(0x3000,word),(0x100,0xbc000000)].foldl
    (fun m (p,w) => load m p w) s

private def run (s : State) : Nat → Option State
  | 0 => some s
  | n+1 => step s >>= fun t => run t n

private def arithmetic : Option Bool := do
  let s ← run (boot [0x4833ffff,0x48700001,0x04804000,0x40c84000,0xc8000000]) 5
  return s.pc == 20 && s.phase == .halted && s.reg 0 == 0xffffffff && s.reg 1 == 1 &&
    s.reg 2 == 0 && s.reg 3 == 1 && (step s).isNone

private def bytesAndBranch : Option Bool := do
  let s ← run (boot [0x49300200,0x4833ffff,0x74100001,0x64900001,0x60d00001,0x80800001,
                     0x48700011,0xc8000000]) 7
  return s.pc == 32 && s.phase == .halted && s.reg 2 == 0xffffffff && s.reg 3 == 255 &&
    s.reg 1 == 0 && readBytes s.mem 0x200 4 == 0xff00

private def callAndReturn : Option Bool := do
  let s ← run (boot [0x9c000001,0xc8000000,0x48700011,0xa3380000]) 4
  let base : State := {pc := 0x40}
  let alias ← step ((load base 0x40 0xa3b80000).setReg 14 0x100)
  return s.pc == 8 && s.phase == .halted && s.reg 14 == 4 && s.reg 1 == 17 &&
    alias.pc == 0x100 && alias.reg 14 == 0x44

private def syscall : Option Bool := do
  let k ← step (user 0xb0000000)
  let u ← step k
  return k.kernel && k.pc == 0x100 && k.cause == 1 && k.epc == 0x400004 && k.estatus == 1 &&
    k.reg 15 == 0x9000 && !k.ie && !u.kernel && u.ie && u.pc == 0x400004 && u.reg 15 == 0xfffffff1

private def retry : Option Bool := do
  let init := ((user 0x7c040000).setReg 0 0xfeedface).setReg 1 0x401000
  let k ← step init
  -- Kernel installs a writable copy of the all-zero data page and executes TLBI; ERET.
  let repaired := load (load (load k 0x2004 0x5017) 0x100 0xc0000000) 0x104 0xbc000000
  let t ← run repaired 3
  return k.cause == 9 && k.badaddr == 0x401000 && k.epc == 0x400000 && readBytes k.mem 0x4000 4 == 0 &&
    t.pc == 0x400004 && !t.kernel && readBytes t.mem 0x5000 4 == 0xfeedface && readBytes t.mem 0x4000 4 == 0

private def switchAddressSpace : Option Bool := do
  let u := (user 0x70040000).setReg 1 0x401000
  let m := [(0x4000,0x11111111),(0x6000,0x22222222),(0x7004,0x8001),(0x8000,0x301b),
            (0x8004,0x6013),(0x100,0xc0000000),(0x104,0xbc000000)].foldl (fun t (p,w) => load t p w) u
  let first ← step m
  let second ← step {m with asid := 8, ptbr := 0x7000}
  let k := {m with kernel := true, ie := false, pc := 0x100, epc := 0x400000, estatus := 1, ptbr := 0x7000}
  let reused ← run k 3
  let revoked ← run (load k 0x8004 0) 3
  return first.reg 0 == 0x11111111 && second.reg 0 == 0x22222222 && reused.reg 0 == 0x22222222 &&
    revoked.cause == 8 && revoked.epc == 0x400000

private def atomic : Option Bool := do
  let u := (((user 0xa4048000).setReg 0 1).setReg 1 0x401000).setReg 2 2
  let refused ← step u
  let miss ← step (load u 0x2004 0x4017)
  let hit ← step {miss with pc := u.pc}
  return refused.cause == 9 && refused.reg 0 == 1 && readBytes refused.mem 0x4000 4 == 0 &&
    miss.reg 0 == 0 && miss.pc == 0x400004 && readBytes miss.mem 0x4000 4 == 0 &&
    hit.reg 0 == 0 && hit.pc == 0x400004 && readBytes hit.mem 0x4000 4 == 2

private def authority : Option Bool := do
  let privileged ← step (user 0xb4000009)
  let reserved ← step (user 0xb0000001)
  let mem := (user 0x70040000).setReg 1 0x401000
  let controller ← step (load mem 0x2004 0xffff0017)
  let uart := inputs (load mem 0x2004 0xffff2017) [.rx 42]
  let consumed ← step uart
  let rejected ← step (load uart 0x3000 0x60040000)
  return privileged.cause == 3 && privileged.badaddr == 0xb4000009 &&
    reserved.cause == 2 && controller.cause == 11 && controller.badaddr == 0x401000 &&
    consumed.reg 0 == 42 && consumed.board.rx.isEmpty && rejected.cause == 11 && rejected.board.rx == [42]

private def ordering : Option Bool := do
  let u := (user 0xa3800000).setReg 14 17
  let misaligned ← step (u.setReg 0 3)
  let jumped ← step (u.setReg 0 0x80000000)
  let absent ← step jumped
  let store ← step ((user 0x7c040000).setReg 1 0x80000001)
  return misaligned.cause == 4 && misaligned.badaddr == 3 && misaligned.reg 14 == 17 &&
    jumped.reg 14 == 0x400004 && absent.cause == 7 && absent.epc == 0x80000000 &&
    absent.badaddr == 0x80000000 && store.cause == 6

private def irq : Option Bool := do
  let u := user 0x4830002a
  let before := {u with board := {u.board with mask := 1, remaining := 1}}
  let preempted ← step (inputs before [.tick 1])
  let ack ← preempted.board.writePort 0xffff0014 1
  let resumed ← run {preempted with board := ack} 2
  let initial := boot [0xc4000000,0x48300001]
  let sleeping ← step {initial with board := before.board}
  let awake ← step (inputs sleeping [.tick 1])
  return preempted.cause == 0x80000000 && preempted.epc == u.pc && preempted.board.ip == 1 &&
    resumed.reg 0 == 42 && !resumed.kernel && sleeping.phase == .waiting && awake.pc == 8 &&
    awake.reg 0 == 1 && awake.cause == 0 && !awake.ie

private def handlerFatal : Option Bool := do
  let u := user 0xb0000000
  let k ← step {u with tvec := 0x4000000}
  let terminal ← step k
  return k.pc == 0x4000000 && terminal.cause == 10 && terminal.epc == k.pc &&
    terminal.badaddr == k.pc && terminal.phase == .fatal && (step terminal).isNone

#guard arithmetic == some true
#guard bytesAndBranch == some true
#guard callAndReturn == some true
#guard syscall == some true
#guard retry == some true
#guard switchAddressSpace == some true
#guard atomic == some true
#guard authority == some true
#guard ordering == some true
#guard irq == some true
#guard handlerFatal == some true

end Dcpu.Conformance
