import Std

namespace Dcpu

abbrev Word := UInt32
abbrev RAM := Std.TreeMap Nat UInt8

/-- Validity of the opcode, including its reserved payload bits. -/
def valid (op p : Nat) : Bool :=
  if op == 0 || (0x2a ≤ op && op ≤ 0x2c) || (0x2f ≤ op && op ≤ 0x32) then p == 0
  else if (1 ≤ op && op ≤ 0x11) || op == 0x29 then p % 0x4000 == 0
  else if op == 0x2d || op == 0x2e then p / 0x40000 % 16 == 0
  else 0x12 ≤ op && op ≤ 0x28

structure Instruction where
  op : Fin 64
  payload : Fin 67108864
  legal : valid op payload = true
  deriving DecidableEq

def encode (i : Instruction) : Word := (i.op.val * 67108864 + i.payload.val).toUInt32

def decode (w : Word) : Option Instruction :=
  let bits := w.toNat
  let op : Fin 64 := ⟨bits / 67108864, by dsimp [bits]; have := w.toNat_lt; omega⟩
  let p : Fin 67108864 := ⟨bits % 67108864, Nat.mod_lt _ (by decide)⟩
  if h : valid op p then some ⟨op, p, h⟩ else none

theorem decode_encode (i : Instruction) : decode (encode i) = some i := by
  rcases i with ⟨⟨o, ho⟩, ⟨p, hp⟩, legal⟩
  have h : o * 67108864 + p < 2^32 := by omega
  have hd : (o * 67108864 + p) / 67108864 = o := by omega
  simp [encode, decode, Nat.toUInt32, UInt32.toNat_ofNat, Nat.mod_eq_of_lt h,
    hd, Nat.mod_eq_of_lt hp, legal]

theorem encode_decode {w : Word} {i : Instruction} (h : decode w = some i) : encode i = w := by
  simp only [decode] at h
  split at h
  · cases h
    change (w.toNat / 67108864 * 67108864 + w.toNat % 67108864).toUInt32 = w
    have hd : w.toNat / 67108864 * 67108864 + w.toNat % 67108864 = w.toNat := by omega
    simp [hd]
  · contradiction

/-- Format payloads are bounded by their types. The opcode's reserved fields
    are checked separately by decode. -/
def payloadR (d a b : Fin 16) : Nat := d.val * 2^22 + a.val * 2^18 + b.val * 2^14
def payloadI (d a : Fin 16) (imm : Fin (2^18)) : Nat := d.val * 2^22 + a.val * 2^18 + imm.val
def payloadU (d : Fin 16) (imm : Fin (2^22)) : Nat := d.val * 2^22 + imm.val

theorem fieldsR (d a b : Fin 16) :
    let p := payloadR d a b
    (p / 4194304, p / 262144 % 16, p / 16384 % 16, p % 16384) = (d.val, a.val, b.val, 0) := by
  simp only [payloadR, Nat.reducePow, Prod.mk.injEq]; omega

theorem fieldsI (d a : Fin 16) (imm : Fin (2^18)) :
    let p := payloadI d a imm
    (p / 4194304, p / 262144 % 16, p % 262144) = (d.val, a.val, imm.val) := by
  have := imm.isLt; simp only [payloadI, Nat.reducePow, Prod.mk.injEq] at *; omega

theorem fieldsU (d : Fin 16) (imm : Fin (2^22)) :
    let p := payloadU d imm
    (p / 4194304, p % 4194304) = (d.val, imm.val) := by
  have := imm.isLt; simp only [payloadU, Nat.reducePow, Prod.mk.injEq] at *; omega

def sx (width value : Nat) : Word :=
  (if value ≥ 2^(width-1) then value + 2^32 - 2^width else value).toUInt32

/-- Branch displacements count words from the instruction following the branch. -/
def relativeTarget (pc : Word) (width field : Nat) : Word :=
  pc + 4 + 4 * sx width field

def signed (v : Word) : Int := v.toBitVec.toInt
def low (v : Int) : Word := (v % (2^32)).toNat.toUInt32
def flag (b : Bool) : Word := if b then 1 else 0

/-- All nonempty fields up to a full word retain their signed integer value
    through the extension used by loads, immediates and branch offsets. -/
theorem signed_sx {n : Nat} (width : n < 32) (field : BitVec (n+1)) :
    signed (sx (n+1) field.toNat) = field.toInt := by
  have limit : 2^n ≤ 2^31 := Nat.pow_le_pow_right (by decide) (by omega)
  have fits := field.isLt
  rw [Nat.pow_succ] at fits
  simp only [signed, sx, BitVec.toInt_eq_toNat_cond, UInt32.toNat_toBitVec,
    Nat.toUInt32, UInt32.toNat_ofNat', Nat.add_sub_cancel, Nat.pow_succ 2 n]
  split <;> split <;> omega

def alu (op : Nat) (x y : Word) : Word :=
  match op with
  | 1 => x+y | 2 => x-y | 3 => x*y
  | 4 => (x.toNat*y.toNat / 2^32).toUInt32
  | 5 => low ((signed x * signed y) / 2^32)
  | 6 => if y == 0 then 0xffffffff else x/y
  | 7 => if y == 0 then 0xffffffff else low ((signed x).tdiv (signed y))
  | 8 => if y == 0 then x else x%y
  | 9 => if y == 0 then x else low ((signed x).tmod (signed y))
  | 10 => x &&& y | 11 => x ||| y | 12 => x ^^^ y
  | 13 => x <<< (y &&& 31) | 14 => x >>> (y &&& 31)
  | 15 => low (signed x / (2^((y &&& 31).toNat) : Int))
  | 16 => flag (x < y) | 17 => flag (signed x < signed y)
  | _ => 0

end Dcpu
