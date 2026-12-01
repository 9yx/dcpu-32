import Dcpu.Isa

namespace Dcpu

theorem division_by_zero (x : Word) :
    alu 6 x 0 = 0xffffffff ∧ alu 7 x 0 = 0xffffffff ∧
    alu 8 x 0 = x ∧ alu 9 x 0 = x := by simp [alu]

theorem signed_division_overflow :
    alu 7 0x80000000 0xffffffff = 0x80000000 ∧
    alu 9 0x80000000 0xffffffff = 0 := by decide

/-- DIVU and REMU reconstruct the dividend in unbounded natural arithmetic. -/
theorem divu_remu_dividend (x y : Word) :
    (alu 8 x y).toNat + y.toNat * (alu 6 x y).toNat = x.toNat := by
  by_cases h : y = 0
  · simp [h, alu]
  · simpa [alu, h] using Nat.mod_add_div x.toNat y.toNat

private theorem word_of_signed (x : Word) : UInt32.ofInt (signed x) = x := by
  apply UInt32.toNat_inj.mp
  change ((x.toBitVec.toInt % 2^32).toNat.toUInt32).toNat = x.toBitVec.toNat
  have bound := x.toBitVec.isLt
  simp only [Nat.toUInt32, UInt32.toNat_ofNat', BitVec.toInt_eq_toNat_cond]
  split <;> omega

/-- DIVS and REMS reconstruct the dividend modulo the architectural word size,
    including the overflowing quotient and the defined zero-divisor result. -/
theorem divs_rems_dividend (x y : Word) : y * alu 7 x y + alu 9 x y = x := by
  by_cases h : y = 0
  · simp [h, alu]
  · simp only [alu, beq_iff_eq, h, ite_false]
    change y * UInt32.ofInt ((signed x).tdiv (signed y)) +
      UInt32.ofInt ((signed x).tmod (signed y)) = x
    simpa only [UInt32.ofInt_add, UInt32.ofInt_mul, word_of_signed] using
      congrArg UInt32.ofInt (Int.mul_tdiv_add_tmod (signed x) (signed y))

end Dcpu
