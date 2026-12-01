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

theorem unsigned_mul_fits (x y : Word) :
    alu 4 x y = 0 ↔ x.toNat * y.toNat < 2^32 := by
  have full := mulhu_mul_product x y
  have bound := (alu 3 x y).toNat_lt
  rw [← UInt32.toNat_inj]
  simp only [UInt32.toNat_zero]
  omega

private theorem sign_fill (v : Word) :
    (alu 15 v 31).toNat = if v.toNat < 2^31 then 0 else 0xffffffff := by
  have hv := v.toNat_lt
  change (low (v.toBitVec.toInt / 2147483648)).toNat = _
  rw [BitVec.toInt_eq_toNat_cond]
  change ((if 2 * v.toNat < 2^32 then (v.toNat : Int) else v.toNat - 2^32) / 2147483648
    % 2^32).toNat.toUInt32.toNat = _
  simp only [Nat.toUInt32, UInt32.toNat_ofNat']
  split <;> split <;> omega

theorem signed_mul_fits (x y : Word) :
    alu 5 x y = alu 15 (alu 3 x y) 31 ↔
      -(2^31) ≤ signed x * signed y ∧ signed x * signed y < 2^31 := by
  have full := mulhs_mul_product x y
  have lo := (alu 3 x y).toNat_lt
  have hi := (alu 5 x y).toNat_lt
  have lower : -(2^62) ≤ signed x * signed y :=
    BitVec.le_toInt_mul_toInt (x := x.toBitVec) (y := y.toBitVec)
  have upper : signed x * signed y ≤ 2^62 :=
    BitVec.toInt_mul_toInt_le (x := x.toBitVec) (y := y.toBitVec)
  rw [← UInt32.toNat_inj, sign_fill]
  split <;> omega

end Dcpu
