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

private theorem mismatch_append (m : RAM) (p q count tail : Nat) :
    firstMismatch m p q (count + tail) =
      (firstMismatch m p q count).orElse (fun _ =>
        (firstMismatch m (p+count) (q+count) tail).map (count + ·)) := by
  induction count generalizing p q with
  | zero => simp [firstMismatch]
  | succ k ih =>
    simp only [Nat.succ_add, firstMismatch]
    split
    · rw [ih]
      cases h : firstMismatch m (p+1) (q+1) k <;>
        simp [Option.orElse, Option.map_map, Function.comp_def, Nat.add_assoc,
          Nat.add_comm, Nat.add_left_comm]
    · rfl

private theorem scan_equal (x n : Nat) : scanWord x x n = none := by
  induction n generalizing x with
  | zero => rfl
  | succ n ih => simp [scanWord, ih]

/-- The aligned path visits successive LDW pairs (four per unrolled block),
then uses byte comparisons for the remainder. Offsets are relative to p. -/
private def scanWords (m : RAM) (p q tail : Nat) : Nat → Option Nat
  | 0 => firstMismatch m p q tail
  | k+1 =>
    let x := readBytes m p 4
    let y := readBytes m q 4
    if x = y then (scanWords m (p+4) (q+4) tail k).map (4 + ·)
    else scanWord x y 4

private theorem mismatch_none_equal (m : RAM) (p q n : Nat)
    (h : firstMismatch m p q n = none) : readBytes m p n = readBytes m q n := by
  induction n generalizing p q with
  | zero => rfl
  | succ n ih =>
    simp only [firstMismatch] at h
    split at h
    next eq =>
      simp only [Option.map_eq_none_iff] at h
      simp [readBytes, eq, ih _ _ h]
    next => contradiction

theorem memcmp_words_and_tail (m : RAM) (p q words tail : Nat) :
    scanWords m p q tail words = firstMismatch m p q (4*words + tail) := by
  induction words generalizing p q with
  | zero => simp [scanWords]
  | succ k ih =>
    rw [show 4*(k+1)+tail = 4+(4*k+tail) by omega, mismatch_append]
    simp only [scanWords]
    split
    next eq =>
      rw [← memcmp_word_first_mismatch, eq, scan_equal, ih]
      rfl
    next ne =>
      rw [memcmp_word_first_mismatch]
      cases h : firstMismatch m p q 4 with
      | none => exact False.elim (ne (mismatch_none_equal _ _ _ _ h))
      | some _ => rfl

private def alignBytes (p : Nat) : Nat := (4 - p % 4) % 4

/-- The XOR/ANDI test at entry selects addresses with equal low two bits. -/
theorem memcmp_alignment_test (p q : UInt32) :
    ((p ^^^ q) &&& 3 = 0) ↔ p % 4 = q % 4 := by bv_decide

/-- Both byte ranges contain the prologue, and each scheduled word access
is aligned and lies wholly within the byte count. -/
theorem memcmp_word_access (p q n : Nat) (long : 16 ≤ n) (same : p%4 = q%4) :
    alignBytes p ≤ n ∧ ∀ i < (n-alignBytes p)/4,
      (p+alignBytes p+4*i)%4 = 0 ∧ (q+alignBytes p+4*i)%4 = 0 ∧
      alignBytes p+4*i+4 ≤ n := by
  unfold alignBytes
  constructor
  · omega
  · intro i bound
    constructor
    · omega
    constructor <;> omega

/-- The byte prologue ends at the first aligned address. The remaining byte
count determines the number of whole words and the final byte tail. -/
private def scanBuffer (m : RAM) (p q n : Nat) : Option Nat :=
  if n < 16 ∨ p%4 ≠ q%4 then firstMismatch m p q n
  else
    let k := alignBytes p
    let rest := n-k
    (firstMismatch m p q k).orElse (fun _ =>
      (scanWords m (p+k) (q+k) (rest%4) (rest/4)).map (k + ·))

theorem memcmp_buffer_first_mismatch (m : RAM) (p q n : Nat) :
    scanBuffer m p q n = firstMismatch m p q n := by
  unfold scanBuffer
  split
  · rfl
  next fast =>
    have fits : alignBytes p ≤ n := by unfold alignBytes; omega
    simp only [memcmp_words_and_tail, Nat.div_add_mod]
    rw [← mismatch_append, Nat.add_sub_of_le fits]

end Dcpu
