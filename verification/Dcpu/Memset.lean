import Dcpu.Board

namespace Dcpu

private def fillBytes (m : RAM) (p : Nat) (byte : UInt8) : Nat → RAM
  | 0 => m
  | n+1 => fillBytes (m.insert p byte) (p+1) byte n

private theorem fillBytes_append (m : RAM) (p : Nat) (byte : UInt8) (left right : Nat) :
    fillBytes (fillBytes m p byte left) (p+left) byte right =
      fillBytes m p byte (left+right) := by
  induction left generalizing m p with
  | zero => simp [fillBytes]
  | succ left ih =>
      simp only [Nat.succ_add, fillBytes]
      rw [show p + (left+1) = p+1+left by omega]
      exact ih _ _

private theorem fillBytes_get (m : RAM) (p : Nat) (byte : UInt8) (n q : Nat) :
    (fillBytes m p byte n).getD q 0 =
      if p ≤ q ∧ q < p+n then byte else m.getD q 0 := by
  induction n generalizing m p with
  | zero =>
      have outside : ¬ (p ≤ q ∧ q < p+0) := by omega
      simp only [fillBytes, ite_eq_right outside]
  | succ n ih =>
      rw [fillBytes, ih]
      by_cases first : q = p
      · subst q
        have inside : p ≤ p ∧ p < p+(n+1) := by omega
        simp [inside]
      · have rest : (p+1 ≤ q ∧ q < p+1+n) ↔ (p ≤ q ∧ q < p+(n+1)) := by omega
        have different : compare p q ≠ .eq := by
          intro equal
          exact first (Std.LawfulEqCmp.eq_of_compare (cmp := compare) equal).symm
        simp [rest, Std.TreeMap.getD_insert, different]

private def repeatedBytes (byte : UInt8) : Nat → Nat
  | 0 => 0
  | n+1 => byte.toNat + 256 * repeatedBytes byte n

private theorem write_repeatedBytes (m : RAM) (p : Nat) (byte : UInt8) (n : Nat) :
    writeBytes m p (repeatedBytes byte n) n = fillBytes m p byte n := by
  induction n generalizing m p with
  | zero => rfl
  | succ n ih =>
      have small := byte.toNat_lt
      have low : (byte.toNat + 256 * repeatedBytes byte n).toUInt8 = byte := by
        apply UInt8.toNat_inj.mp
        change (byte.toNat + 256 * repeatedBytes byte n) % 256 = byte.toNat
        omega
      have high : (byte.toNat + 256 * repeatedBytes byte n) / 256 = repeatedBytes byte n := by
        omega
      simp only [repeatedBytes, writeBytes, low, high, fillBytes]
      exact ih _ _

/-- This is the ANDI and MUL sequence used to spread the C int's low byte. -/
def memsetWord (value : Word) : Word :=
  (value &&& 255) * 0x01010101

private theorem memsetWord_value (value : Word) :
    (memsetWord value).toNat = repeatedBytes value.toUInt8 4 := by
  have mask : (value &&& 255).toNat = value.toUInt8.toNat := by
    rw [UInt32.toNat_and, UInt32.toNat_toUInt8]
    exact Nat.and_two_pow_sub_one_eq_mod value.toNat 8
  have small := value.toUInt8.toNat_lt
  simp only [memsetWord, UInt32.toNat_mul, mask, UInt32.toNat_ofNat,
    Nat.reducePow, Nat.reduceMod, repeatedBytes]
  rw [Nat.mod_eq_of_lt (by omega : value.toUInt8.toNat * 16843009 < 4294967296)]
  omega

theorem memset_word_writes_four_bytes (m : RAM) (p : Nat) (value : Word) :
    writeBytes m p (memsetWord value).toNat 4 = fillBytes m p value.toUInt8 4 := by
  rw [memsetWord_value, write_repeatedBytes]

private def fillWords (m : RAM) (p : Nat) (value : Word) : Nat → RAM
  | 0 => m
  | n+1 => fillWords (writeBytes m p (memsetWord value).toNat 4) (p+4) value n

private theorem fillWords_exact (m : RAM) (p : Nat) (value : Word) (n : Nat) :
    fillWords m p value n = fillBytes m p value.toUInt8 (4*n) := by
  induction n generalizing m p with
  | zero => rfl
  | succ n ih =>
      rw [fillWords, memset_word_writes_four_bytes, ih, fillBytes_append]
      congr 1
      omega

private def fillBlocks (m : RAM) (p : Nat) (value : Word) : Nat → RAM
  | 0 => m
  | n+1 => fillBlocks (fillWords m p value 8) (p+32) value n

private theorem fillBlocks_exact (m : RAM) (p : Nat) (value : Word) (n : Nat) :
    fillBlocks m p value n = fillBytes m p value.toUInt8 (32*n) := by
  induction n generalizing m p with
  | zero => rfl
  | succ n ih =>
      rw [fillBlocks, fillWords_exact, ih, fillBytes_append]
      congr 1
      omega

def memsetPrefix (p : Nat) : Nat := (4 - p % 4) % 4

/-- Byte prefix, eight-word blocks, whole-word remainder and byte tail. -/
def runtimeMemset (m : RAM) (p n : Nat) (value : Word) : RAM :=
  let byte := value.toUInt8
  if n < 16 then fillBytes m p byte n
  else
    let lead := memsetPrefix p
    let rest := n-lead
    let blocks := rest / 32
    let words := rest % 32 / 4
    let prefilled := fillBytes m p byte lead
    let batched := fillBlocks prefilled (p+lead) value blocks
    let aligned := fillWords batched (p+lead+32*blocks) value words
    fillBytes aligned (p+lead+32*blocks+4*words) byte (rest % 32 % 4)

theorem runtimeMemset_zero (m : RAM) (p : Nat) (value : Word) :
    runtimeMemset m p 0 value = m := rfl

/-- This includes the zero-length case and rules out any write outside the interval. -/
theorem runtimeMemset_byte (m : RAM) (p n q : Nat) (value : Word) :
    (runtimeMemset m p n value).getD q 0 =
      if p ≤ q ∧ q < p+n then value.toUInt8 else m.getD q 0 := by
  have same : runtimeMemset m p n value = fillBytes m p value.toUInt8 n := by
    unfold runtimeMemset
    split
    · rfl
    · simp only [fillBlocks_exact, fillWords_exact, fillBytes_append, Nat.add_assoc]
      congr 1
      have prefixSmall : memsetPrefix p < 4 := Nat.mod_lt _ (by decide)
      omega
  rw [same, fillBytes_get]

/-- Every wide store starts at a representable aligned address. Its four bytes
    stay inside the requested interval and the same 4 KiB page. -/
theorem runtimeMemset_word_address (p n : Word) (index : Nat)
    (inside : index < (n.toNat - memsetPrefix p.toNat) / 4)
    (fits : p.toNat + n.toNat ≤ 2^32) :
    let address := p.toNat + memsetPrefix p.toNat + 4*index
    address.toUInt32.toNat = address ∧
      address % 4 = 0 ∧ address + 4 ≤ p.toNat + n.toNat ∧ address % 4096 + 4 ≤ 4096 := by
  intro address
  have bounded : address + 4 ≤ p.toNat + n.toNat := by dsimp [address]; omega
  have aligned : address % 4 = 0 := by
    dsimp [address, memsetPrefix]
    omega
  have samePage : address % 4096 + 4 ≤ 4096 := by omega
  have representable : address.toUInt32.toNat = address := by
    change address % 2^32 = address
    exact Nat.mod_eq_of_lt (by omega)
  exact ⟨representable, aligned, bounded, samePage⟩

end Dcpu
