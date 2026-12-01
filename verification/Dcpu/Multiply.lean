import Dcpu.Isa

namespace Dcpu

/-- Concatenating MULHU and MUL recovers the full unsigned product. -/
theorem mulhu_mul_product (x y : Word) :
    2^32 * (alu 4 x y).toNat + (alu 3 x y).toNat = x.toNat * y.toNat := by
  have hx : x.toNat < 2^32 := x.toBitVec.isLt
  have hy : y.toNat < 2^32 := y.toBitVec.isLt
  have bound := Nat.mul_le_mul (Nat.le_pred_of_lt hx) (Nat.le_pred_of_lt hy)
  simp only [Nat.reducePow, Nat.pred_eq_sub_one, Nat.reduceSub, Nat.reduceMul] at bound
  simp only [alu, Nat.toUInt32, UInt32.toNat_ofNat', UInt32.toNat_mul]
  omega

private theorem signed_mod_word (x : Word) : signed x % 2^32 = (x.toNat : Int) := by
  have hx : x.toBitVec.toNat < 2^32 := x.toBitVec.isLt
  change x.toBitVec.toInt % 2^32 = (x.toBitVec.toNat : Int)
  rw [BitVec.toInt_eq_toNat_cond]
  split <;> omega

/-- Concatenating MULHS and MUL gives the 64-bit two's-complement product. -/
theorem mulhs_mul_product (x y : Word) :
    (2^32 : Int) * (alu 5 x y).toNat + (alu 3 x y).toNat =
      (signed x * signed y) % 2^64 := by
  have lo : (signed x * signed y) % 2^32 = ((alu 3 x y).toNat : Int) := by
    rw [Int.mul_emod, signed_mod_word, signed_mod_word]
    simp [alu]
  simp only [alu, low, Nat.toUInt32, UInt32.toNat_ofNat'] at *
  omega

end Dcpu
