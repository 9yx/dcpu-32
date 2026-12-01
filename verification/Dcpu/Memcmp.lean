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

/-- Four executions of the mask, compare and shift sequence. Exhausting the
word without taking the subtraction branch gives `none`. -/
private def wordDifference (x y : UInt32) : Nat → Option UInt32
  | 0 => none
  | n+1 =>
    let a := x &&& 255
    let b := y &&& 255
    if a = b then wordDifference (x >>> 8) (y >>> 8) n else some (a - b)

private def packWord (a b c d : UInt8) : UInt32 :=
  a.toUInt32 ||| (b.toUInt32 <<< 8) ||| (c.toUInt32 <<< 16) ||| (d.toUInt32 <<< 24)

private theorem pack_low (a b c d : UInt8) :
    packWord a b c d &&& 255 = a.toUInt32 := by
  unfold packWord
  bv_decide

private theorem pack_shift (a b c d : UInt8) :
    packWord a b c d >>> 8 = packWord b c d 0 := by
  unfold packWord
  bv_decide

/-- An unequal pair of little-endian words takes the subtraction branch
within four iterations. The return register contains the unsigned-byte
difference at the earliest differing address, including negative differences
in 32-bit two's complement. -/
theorem memcmp_unequal_word_result (a b c d e f g h : UInt8)
    (different : packWord a b c d ≠ packWord e f g h) :
    wordDifference (packWord a b c d) (packWord e f g h) 4 =
      some (if a ≠ e then a.toUInt32 - e.toUInt32
        else if b ≠ f then b.toUInt32 - f.toUInt32
        else if c ≠ g then c.toUInt32 - g.toUInt32
        else d.toUInt32 - h.toUInt32) := by
  have inject (i j : UInt8) : (i.toUInt32 = j.toUInt32) ↔ i = j := by bv_decide
  simp only [wordDifference, pack_low, pack_shift, inject]
  by_cases ha : a = e <;> simp [ha]
  by_cases hb : b = f <;> simp [hb]
  by_cases hc : c = g <;> simp [hc]
  have hd : d ≠ h := by
    intro eq
    exact different (by simp [ha, hb, hc, eq])
  simp [hd]

end Dcpu
