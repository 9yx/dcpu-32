import Dcpu.Machine

namespace Dcpu.RustLowering

/-- From the backend's jump slot: discard the low two byte-address bits,
    then keep the low 26 bits of the word displacement. -/
def j26 (delta : Word) : Instruction where
  op := 0x26
  payload := ⟨delta.toNat / 4 % 67108864, Nat.mod_lt _ (by decide)⟩
  legal := by rfl

/-- In unsigned representation the signed byte interval [-2²⁷, 2²⁷)
    occupies the two ends of the 32-bit word range. -/
def fitsJ26 (delta : Word) : Prop :=
  delta.toNat < 134217728 ∨ 4160749568 ≤ delta.toNat

private theorem recover_delta (delta : Word) (aligned : delta.toNat % 4 = 0)
    (fits : fitsJ26 delta) :
    4 * sx 26 (j26 delta).payload.val = delta := by
  apply UInt32.toNat_inj.mp
  have bound := delta.toNat_lt
  unfold fitsJ26 at fits
  by_cases h : 33554432 ≤ delta.toNat / 4 % 67108864 <;>
    simp [j26, sx, h, UInt32.toNat_mul, Nat.toUInt32, UInt32.toNat_ofNat] <;> omega

/-- Literal bit operations used in the native jump encoder. -/
def slotWord (delta : Word) : Word :=
  ((0x26 : Word) <<< 26) ||| ((delta >>> 2) &&& 0x3ffffff)

theorem slotWord_encoding (delta : Word) : slotWord delta = encode (j26 delta) := by
  let mask : Word := 0x3ffffff
  let payload := (delta >>> 2) &&& mask
  have raw : slotWord delta = 0x98000000 + payload := by
    dsimp [slotWord,payload,mask]
    bv_decide
  have field : payload.toNat = delta.toNat / 4 % 67108864 := by
    change ((delta >>> 2) &&& 0x3ffffff).toNat = _
    rw [UInt32.toNat_and, UInt32.toNat_shiftRight]
    change (delta.toNat >>> 2) &&& (2^26 - 1) = _
    rw [Nat.and_two_pow_sub_one_eq_mod, Nat.shiftRight_eq_div_pow]
  rw [raw]
  apply UInt32.toNat_inj.mp
  change (0x98000000 + payload : Word).toNat =
    ((38*67108864 + delta.toNat / 4 % 67108864).toUInt32).toNat
  simp [field, Nat.toUInt32, UInt32.toNat_ofNat]

/-- Decoding and executing a jump slot for an accepted source/target pair
    transfers control to the requested original address, preserving other state.
    The displacement calculation and next-PC addition both wrap at 32 bits. -/
theorem jump_slot_correct (s : State) (target : Word)
    (sourceAligned : s.pc.toNat % 4 = 0) (targetAligned : target.toNat % 4 = 0)
    (fits : fitsJ26 (target - (s.pc+4))) :
    let i := j26 (target - (s.pc+4))
    decode (slotWord (target - (s.pc+4))) = some i ∧ execute s i = .ok {s with pc := target} := by
  let delta := target - (s.pc+4)
  have aligned : delta.toNat % 4 = 0 := by
    have h := s.pc.toNat_lt
    dsimp [delta]
    simp [UInt32.toNat_sub, UInt32.toNat_add]
    omega
  have offset := recover_delta delta aligned fits
  constructor
  · rw [slotWord_encoding, decode_encode]
  · change Except.ok {s with pc := s.pc+4 + 4 * sx 26 (j26 delta).payload.val} = _
    rw [offset]
    have cancel : s.pc+4 + delta = target := by dsimp [delta]; bv_decide
    rw [cancel]

end Dcpu.RustLowering
