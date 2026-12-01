import Dcpu.Board

namespace Dcpu

/-- Address of the first differing byte relative to the two RAM slices. -/
private def firstMismatch (m : RAM) (p q : Nat) : Nat → Option Nat
  | 0 => none
  | n+1 => if m.getD p 0 = m.getD q 0 then
      (firstMismatch m (p+1) (q+1) n).map Nat.succ else some 0

/-- Models the low-byte comparison and logical right shift of the mismatch loop. -/
private def scanWord (x y : Nat) : Nat → Option Nat
  | 0 => none
  | n+1 => if x % 256 = y % 256 then
      (scanWord (x/256) (y/256) n).map Nat.succ else some 0

private theorem scan_readBytes (m : RAM) (p q n : Nat) :
    scanWord (readBytes m p n) (readBytes m q n) n = firstMismatch m p q n := by
  induction n generalizing p q with
  | zero => rfl
  | succ n ih =>
    have hp := (m.getD p 0).toNat_lt
    have hq := (m.getD q 0).toNat_lt
    have shift (b : UInt8) (rest : Nat) : (b.toNat + 256 * rest) / 256 = rest := by
      have := b.toNat_lt
      omega
    simp only [readBytes, scanWord, firstMismatch, Nat.add_mul_mod_self_left,
      Nat.mod_eq_of_lt hp, Nat.mod_eq_of_lt hq, shift, UInt8.toNat_inj, ih]

/-- Comparing low bytes in a little-endian LDW finds the same first mismatch
as four unsigned byte reads in increasing address order. -/
theorem memcmp_word_first_mismatch (m : RAM) (p q : Nat) :
    scanWord (readBytes m p 4) (readBytes m q 4) 4 = firstMismatch m p q 4 :=
  scan_readBytes m p q 4

end Dcpu
