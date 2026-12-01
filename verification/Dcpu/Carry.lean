import Dcpu.Isa

namespace Dcpu

/-- Recover the exact unsigned sum using ADD and a comparison with an addend. -/
theorem add_carry (x y : Word) :
    (alu 1 x y).toNat + 2^32 * (alu 16 (alu 1 x y) x).toNat = x.toNat + y.toNat := by
  have hx := x.toNat_lt
  have hy := y.toNat_lt
  simp only [alu, flag, decide_eq_true_eq, UInt32.lt_iff_toNat_lt, UInt32.toNat_add]
  split <;> simp_all <;> omega

/-- A borrow from the next limb contributes exactly one word to the minuend. -/
theorem sub_borrow (x y : Word) :
    (alu 2 x y).toNat + y.toNat = x.toNat + 2^32 * (alu 16 x y).toNat := by
  have hx := x.toNat_lt
  have hy := y.toNat_lt
  simp only [alu, flag, decide_eq_true_eq, UInt32.lt_iff_toNat_lt, UInt32.toNat_sub]
  split <;> simp_all <;> omega

private def pairValue (hi lo : Word) : Nat := 2^32 * hi.toNat + lo.toNat

theorem add_pair (xh xl yh yl : Word) :
    let lo := alu 1 xl yl
    let hi := alu 1 (alu 1 xh yh) (alu 16 lo xl)
    pairValue hi lo = (pairValue xh xl + pairValue yh yl) % 2^64 := by
  have carry := add_carry xl yl
  dsimp only
  simp only [pairValue, alu, UInt32.toNat_add] at *
  have hl := (xl + yl).toNat_lt
  simp only [UInt32.toNat_add] at hl
  omega

theorem sub_pair (xh xl yh yl : Word) :
    let lo := alu 2 xl yl
    let hi := alu 2 (alu 2 xh yh) (alu 16 xl yl)
    pairValue hi lo = (2^64 + pairValue xh xl - pairValue yh yl) % 2^64 := by
  have borrow := sub_borrow xl yl
  have hx := xh.toNat_lt
  have hy := yh.toNat_lt
  have hyl := yl.toNat_lt
  have hb := (alu 16 xl yl).toNat_lt
  have hl := (alu 2 xl yl).toNat_lt
  dsimp only
  simp only [pairValue, alu, UInt32.toNat_sub] at *
  omega

end Dcpu
