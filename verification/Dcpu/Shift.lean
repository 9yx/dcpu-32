import Dcpu.Isa

namespace Dcpu

private theorem shift_count (y : Word) : (y &&& 31).toNat = y.toNat % 32 := by
  rw [UInt32.toNat_and]
  change y.toNat &&& (2^5 - 1) = y.toNat % 2^5
  exact Nat.and_two_pow_sub_one_eq_mod _ _

theorem shl_product (x y : Word) :
    (alu 13 x y).toNat = x.toNat * 2^(y.toNat % 32) % 2^32 := by
  simp only [alu, UInt32.toNat_shiftLeft, shift_count, Nat.mod_mod, Nat.shiftLeft_eq]

theorem shr_quotient (x y : Word) :
    (alu 14 x y).toNat = x.toNat / 2^(y.toNat % 32) := by
  simp only [alu, UInt32.toNat_shiftRight, shift_count, Nat.mod_mod, Nat.shiftRight_eq_div_pow]

/-- The arithmetic shift fills vacated bits with the sign bit. -/
theorem asr_sign_extend (x y : Word) :
    (alu 15 x y).toBitVec = x.toBitVec.sshiftRight (y.toNat % 32) := by
  simp only [alu, shift_count, BitVec.sshiftRight_eq, Int.shiftRight_eq_div_pow, Int.natCast_pow, Int.cast_ofNat_Int]
  apply BitVec.eq_of_toNat_eq
  simp [low, signed, Nat.toUInt32, BitVec.toNat_ofInt]
  exact Int.emod_lt_of_pos _ (by decide)

theorem asr_signed_quotient (x y : Word) :
    signed (alu 15 x y) = signed x / 2^(y.toNat % 32) := by
  simp only [signed, asr_sign_extend, BitVec.toInt_sshiftRight, Int.shiftRight_eq_div_pow, Int.natCast_pow, Int.cast_ofNat_Int]

end Dcpu
