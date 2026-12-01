import Dcpu.Isa

namespace Dcpu.NativeRelocations

/-- Replace one relocation field in an existing instruction word. -/
def patch (word mask value : Word) : Word :=
  (word &&& (~~~mask)) ||| (value &&& mask)

theorem preserves_other_bits (word mask value : Word) :
    (patch word mask value &&& (~~~mask)) = (word &&& (~~~mask)) := by
  apply UInt32.toBitVec_inj.mp
  simp [patch, BitVec.and_or_distrib_right, BitVec.and_assoc]

theorem writes_field (word mask value : Word) :
    (patch word mask value &&& mask) = (value &&& mask) := by
  apply UInt32.toBitVec_inj.mp
  simp [patch, BitVec.and_or_distrib_right, BitVec.and_assoc]

/-- LLVM emits a LUI followed by an ORI whose immediate bits 17:10 are zero.
    Read their architectural U22 and I18 fields after applying HI22 and LO10. -/
theorem symbol_address (lui ori sym addend : Word) (clean : ori &&& 0x3fc00 = 0) :
    let addr := sym + addend
    let hi := patch lui 0x3fffff (addr >>> 10)
    let lo := patch ori 0x3ff addr
    (((hi &&& 0x3fffff) <<< 10) ||| (lo &&& 0x3ffff)) = addr := by
  dsimp only
  generalize sym + addend = addr
  rw [writes_field]
  have low : patch ori 0x3ff addr &&& 0x3ffff = addr &&& 0x3ff := by
    apply UInt32.toBitVec_inj.mp
    have hc := congrArg UInt32.toBitVec clean
    simp at hc
    simp [patch, BitVec.and_or_distrib_right, BitVec.and_assoc, hc]
  rw [low]
  apply UInt32.toBitVec_inj.mp
  simp
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  have maskBit (width index : Nat) :
      (BitVec.ofNat 32 (2^width - 1)).getLsbD index =
        (decide (index < 32) && decide (index < width)) := by
    simp [BitVec.getLsbD_ofNat]
  simp only [BitVec.getLsbD_or, BitVec.getLsbD_shiftLeft, BitVec.getLsbD_and,
    BitVec.getLsbD_ushiftRight]
  rw [maskBit 22 (i-10), maskBit 10 i]
  by_cases h : i < 10
  · simp [hi, h]
  · have j : i - 10 < 22 := by omega
    have k : i - 10 < 32 := by omega
    have eq : 10 + (i - 10) = i := by omega
    simp [hi, h, j, k, eq]

private theorem patch_mod (w : Nat) (original mask value : Word)
    (low : mask.toNat = 2^w - 1) :
    (patch original mask value).toNat % 2^w = value.toNat % 2^w := by
  simpa only [UInt32.toNat_and, low, Nat.and_two_pow_sub_one_eq_mod] using
    congrArg UInt32.toNat (writes_field original mask value)

private theorem aligned_mod_four (delta : Word) (aligned : delta &&& 3 = 0) :
    delta.toNat % 4 = 0 := by
  have h := congrArg UInt32.toNat aligned
  rw [UInt32.toNat_and, show (3 : Word).toNat = 2^2 - 1 by decide,
    Nat.and_two_pow_sub_one_eq_mod] at h
  exact h

theorem pc18_destination (pc delta original : Word)
    (aligned : delta &&& 3 = 0)
    (fits : delta < 0x80000 ∨ 0xfff80000 ≤ delta) :
    relativeTarget pc 18 ((patch original 0x3ffff (delta >>> 2)).toNat % 2^18) =
      pc + 4 + delta := by
  rw [patch_mod 18 _ _ _ (by decide)]
  apply congrArg (fun x : Word => pc + 4 + x)
  apply UInt32.toNat_inj.mp
  have ha := aligned_mod_four delta aligned
  have bound := delta.toNat_lt
  simp [UInt32.lt_iff_toNat_lt, UInt32.le_iff_toNat_le] at fits
  simp [sx, UInt32.toNat_mul, Nat.shiftRight_eq_div_pow]
  split <;> omega

theorem pc26_destination (pc delta original : Word)
    (aligned : delta &&& 3 = 0)
    (fits : delta < 0x8000000 ∨ 0xf8000000 ≤ delta) :
    relativeTarget pc 26 ((patch original 0x3ffffff (delta >>> 2)).toNat % 2^26) =
      pc + 4 + delta := by
  rw [patch_mod 26 _ _ _ (by decide)]
  apply congrArg (fun x : Word => pc + 4 + x)
  apply UInt32.toNat_inj.mp
  have ha := aligned_mod_four delta aligned
  have bound := delta.toNat_lt
  simp [UInt32.lt_iff_toNat_lt, UInt32.le_iff_toNat_le] at fits
  simp [sx, UInt32.toNat_mul, Nat.shiftRight_eq_div_pow]
  split <;> omega

/-- Every destination decodable from a PC18 field passes the linker's
    alignment and signed byte-range checks, including at address wraparound. -/
theorem pc18_encodable (pc field : Word) :
    let target := relativeTarget pc 18 (field.toNat % 2^18)
    let delta := target - (pc + 4)
    delta &&& 3 = 0 ∧ (delta < 0x80000 ∨ 0xfff80000 ≤ delta) := by
  dsimp only [relativeTarget]
  rw [UInt32.add_comm (pc + 4), UInt32.add_sub_cancel]
  rw [← UInt32.toNat_inj, UInt32.lt_iff_toNat_lt, UInt32.le_iff_toNat_le]
  simp [sx, UInt32.toNat_mul]
  rw [show (3 : Nat) = 2^2 - 1 by decide, Nat.and_two_pow_sub_one_eq_mod]
  split <;> omega

/-- PC26 has the same alignment requirement and a signed 28-bit byte range. -/
theorem pc26_encodable (pc field : Word) :
    let target := relativeTarget pc 26 (field.toNat % 2^26)
    let delta := target - (pc + 4)
    delta &&& 3 = 0 ∧ (delta < 0x8000000 ∨ 0xf8000000 ≤ delta) := by
  dsimp only [relativeTarget]
  rw [UInt32.add_comm (pc + 4), UInt32.add_sub_cancel]
  rw [← UInt32.toNat_inj, UInt32.lt_iff_toNat_lt, UInt32.le_iff_toNat_le]
  simp [sx, UInt32.toNat_mul]
  rw [show (3 : Nat) = 2^2 - 1 by decide, Nat.and_two_pow_sub_one_eq_mod]
  split <;> omega

end Dcpu.NativeRelocations
