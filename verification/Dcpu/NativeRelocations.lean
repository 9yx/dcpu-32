import Dcpu.Isa

namespace Dcpu.NativeRelocations

/-- Replace one relocation field in an existing instruction word. -/
def patch (word mask value : Word) : Word :=
  (word &&& (~~~mask)) ||| (value &&& mask)

theorem preserves_other_bits (word mask value : Word) :
    (patch word mask value &&& (~~~mask)) = (word &&& (~~~mask)) := by
  unfold patch
  bv_decide

/-- LLVM emits a LUI followed by an ORI whose immediate bits 17:10 are zero.
    Read their architectural U22 and I18 fields after applying HI22 and LO10. -/
theorem symbol_address (lui ori sym addend : Word) (clean : ori &&& 0x3fc00 = 0) :
    let addr := sym + addend
    let hi := patch lui 0x3fffff (addr >>> 10)
    let lo := patch ori 0x3ff addr
    (((hi &&& 0x3fffff) <<< 10) ||| (lo &&& 0x3ffff)) = addr := by
  simp only [patch]
  bv_decide

/-- The CPU sign-extends the word displacement, scales by four, and
    branches relative to the next PC. -/
def destination (pc field mask sign : Word) : Word :=
  let imm := field &&& mask
  let signed : Word := if imm &&& sign = 0 then imm else imm ||| (~~~mask)
  pc + (4 : Word) + (signed <<< (2 : Word))

theorem pc18_destination (pc delta original : Word)
    (aligned : delta &&& 3 = 0)
    (fits : delta < 0x80000 ∨ 0xfff80000 ≤ delta) :
    destination pc (patch original 0x3ffff (delta >>> 2)) 0x3ffff 0x20000 =
      pc + 4 + delta := by
  unfold destination patch
  bv_decide

theorem pc26_destination (pc delta original : Word)
    (aligned : delta &&& 3 = 0)
    (fits : delta < 0x8000000 ∨ 0xf8000000 ≤ delta) :
    destination pc (patch original 0x3ffffff (delta >>> 2)) 0x3ffffff 0x2000000 =
      pc + 4 + delta := by
  unfold destination patch
  bv_decide

end Dcpu.NativeRelocations
