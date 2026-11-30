import Dcpu.Memory

namespace Dcpu

structure TlbEntry where
  asid : Word
  vpn : Word
  pte : Word

abbrev Tlb := Fin 256 → Option TlbEntry

def Tlb.slot (asid va : Word) : Fin 256 :=
  Fin.ofNat 256 (((va >>> 12) ^^^ asid).toNat)

def Tlb.lookup (cache : Tlb) (asid va : Word) : Option Word := do
  let entry ← cache (Tlb.slot asid va)
  guard (entry.asid == asid && entry.vpn == (va >>> 12))
  return entry.pte

def Tlb.invalidate (cache : Tlb) (asid : Word) : Tlb := fun slot =>
  (cache slot).filter fun entry => entry.asid != asid

def Tlb.fill (cache : Tlb) (asid va pte : Word) : Tlb := fun slot =>
  if slot = Tlb.slot asid va then some ⟨asid, va >>> 12, pte⟩ else cache slot

theorem Tlb.lookup_invalidated_asid (cache : Tlb) (asid va : Word) :
    (cache.invalidate asid).lookup asid va = none := by
  cases old : cache (Tlb.slot asid va) with
  | none => simp [Tlb.lookup, Tlb.invalidate, old]
  | some entry =>
      by_cases same : entry.asid = asid <;>
        simp [Tlb.lookup, Tlb.invalidate, old, Option.filter, same, guard]

theorem Tlb.lookup_other_asid (cache : Tlb) (flushed asid va : Word) (other : asid ≠ flushed) :
    (cache.invalidate flushed).lookup asid va = cache.lookup asid va := by
  cases old : cache (Tlb.slot asid va) with
  | none => simp [Tlb.lookup, Tlb.invalidate, old]
  | some entry =>
      by_cases same : entry.asid = flushed
      · have wrong : flushed ≠ asid := Ne.symm other
        simp [Tlb.lookup, Tlb.invalidate, old, Option.filter, same, wrong, guard] <;> rfl
      · simp [Tlb.lookup, Tlb.invalidate, old, Option.filter, same]

theorem Tlb.lookup_filled (cache : Tlb) (asid va pte : Word) :
    (cache.fill asid va pte).lookup asid va = some pte := by
  simp [Tlb.lookup, Tlb.fill, guard]

theorem Tlb.lookup_collision (cache : Tlb) (asid va pte otherAsid otherVa : Word)
    (collision : Tlb.slot otherAsid otherVa = Tlb.slot asid va)
    (different : asid ≠ otherAsid ∨ (va >>> 12) ≠ (otherVa >>> 12)) :
    (cache.fill asid va pte).lookup otherAsid otherVa = none := by
  rcases different with tag | page <;> simp [Tlb.lookup, Tlb.fill, guard, *]

def Tlb.probe (cache : Tlb) (s : State) (va : Word) : Option Word × Tlb :=
  match cache.lookup s.asid va with
  | some pte => (some pte, cache)
  | none =>
      match (leaf s va).filter validUserLeaf with
      | some pte => (some pte, cache.fill s.asid va pte)
      | none => (none, cache)

def Tlb.translate (cache : Tlb) (s : State) (k : Access) (va : Word) : Option Mapping :=
  if s.kernel then some ⟨va, false⟩ else do
    let pte ← (cache.probe s va).1
    guard (k.accepts pte)
    return fromLeaf pte va

/-- A hit is coherent when it still agrees with the current root and RAM. -/
theorem Tlb.translate_of_coherent_hit (cache : Tlb) (s : State) (k : Access) (va : Word)
    (coherent : ∀ pte, cache.lookup s.asid va = some pte → leaf s va = some pte) :
    cache.translate s k va = Dcpu.translate s k va := by
  cases hit : cache.lookup s.asid va with
  | some pte => simp [Tlb.translate, Tlb.probe, hit, Dcpu.translate, coherent pte hit]
  | none =>
      cases walked : leaf s va with
      | none => simp [Tlb.translate, Tlb.probe, hit, Dcpu.translate, walked]
      | some pte =>
          cases valid : validUserLeaf pte <;>
            simp [Tlb.translate, Tlb.probe, hit, Dcpu.translate, walked,
              Option.filter, valid, Access.accepts, guard] <;> rfl

theorem Tlb.translate_after_tlbi (cache : Tlb) (s : State) (k : Access) (va : Word) :
    (cache.invalidate s.asid).translate s k va = Dcpu.translate s k va := by
  apply Tlb.translate_of_coherent_hit
  simp [Tlb.lookup_invalidated_asid]

end Dcpu
