// Instructions selected by LLVM and encoded by the native DCPU32 MC layer.
class DInst<dag outputs, dag inputs, string asm, list<dag> pattern = []>
    : Instruction {
  let Namespace = "DCPU32";
  let OutOperandList = outputs;
  let InOperandList = inputs;
  let AsmString = asm;
  let Pattern = pattern;
  let Size = 4;
  let hasSideEffects = 0;
  let mayLoad = 0;
  let mayStore = 0;
}
class RR<string mnemonic, SDNode op> : DInst<(outs GPR:$dst),
    (ins GPR:$lhs, GPR:$rhs), mnemonic#" $dst, $lhs, $rhs",
    [(set GPR:$dst, (op GPR:$lhs, GPR:$rhs))]>;
class RRCompare<string mnemonic> : DInst<(outs GPR:$dst),
    (ins GPR:$lhs, GPR:$rhs), mnemonic#" $dst, $lhs, $rhs">;
def ADD : RR<"ADD", add>;
def SUB : RR<"SUB", sub>;
def MUL : RR<"MUL", mul>;
def MULHU : RR<"MULHU", mulhu>;
def MULHS : RR<"MULHS", mulhs>;
def DIVU : RR<"DIVU", udiv>;
def DIVS : RR<"DIVS", sdiv>;
def REMU : RR<"REMU", urem>;
def REMS : RR<"REMS", srem>;
def AND : RR<"AND", and>;
def BOR : RR<"BOR", or>;
def XOR : RR<"XOR", xor>;
def SHL : RR<"SHL", shl>;
def SHR : RR<"SHR", srl>;
def ASR : RR<"ASR", sra>;
def SLTU : RRCompare<"SLTU">;
def SLTS : RRCompare<"SLTS">;

def immS18 : ImmLeaf<i32, [{ return isInt<18>(Imm); }]>;
def immU18 : ImmLeaf<i32, [{ return isUInt<18>(Imm); }]>;
class RI<string mnemonic, SDNode op, PatFrag immPat> : DInst<(outs GPR:$dst),
    (ins GPR:$lhs, i32imm:$rhs), mnemonic#" $dst, $lhs, $rhs",
    [(set GPR:$dst, (op GPR:$lhs, immPat:$rhs))]>;
def ADDI : RI<"ADDI", add, immS18>;
def ANDI : RI<"ANDI", and, immU18>;
def ORI : RI<"ORI", or, immU18>;
def XORI : RI<"XORI", xor, immU18>;
def LUI : DInst<(outs GPR:$dst), (ins i32imm:$upper), "LUI $dst, $upper">;
let isNotDuplicable = 1 in
  def AUIPC : DInst<(outs GPR:$dst), (ins i32imm:$upper), "AUIPC $dst, $upper">;

let isPseudo = 1, isMoveImm = 1, Size = 8 in
def LI : DInst<(outs GPR:$dst), (ins i32imm:$imm), "LI $dst, $imm">;
let isPseudo = 1, isMoveReg = 1 in
def MOV : DInst<(outs GPR:$dst), (ins GPR:$src), "SET $dst, $src">;

def memaddr : Operand<i32> {
  let MIOperandInfo = (ops GPR:$base, i32imm:$offset);
}
def addr : ComplexPattern<i32, 2, "selectAddr">;
class DLoad<string mnemonic, PatFrag loadOp> : DInst<(outs GPR:$dst),
    (ins memaddr:$ptr), mnemonic#" $dst, $ptr",
    [(set GPR:$dst, (loadOp addr:$ptr))]> { let mayLoad = 1; }
class DStore<string mnemonic, PatFrag storeOp> : DInst<(outs),
    (ins GPR:$src, memaddr:$ptr), mnemonic#" $src, $ptr",
    [(storeOp GPR:$src, addr:$ptr)]> { let mayStore = 1; }
def LDBU : DLoad<"LDBU", zextloadi8>;
def LDBS : DLoad<"LDBS", sextloadi8>;
def LDHU : DLoad<"LDHU", zextloadi16>;
def LDHS : DLoad<"LDHS", sextloadi16>;
def LDW : DLoad<"LDW", load>;
def STB : DStore<"STB", truncstorei8>;
def STH : DStore<"STH", truncstorei16>;
def STW : DStore<"STW", store>;
def : Pat<(extloadi8 addr:$ptr), (LDBU addr:$ptr)>;
def : Pat<(extloadi16 addr:$ptr), (LDHU addr:$ptr)>;

// The chip commits each naturally aligned memory transfer in one step.
// TableGen preserves the atomic memory operand and the DAG chain on each MI.
def : Pat<(atomic_load_32 addr:$ptr), (LDW addr:$ptr)>;
def : Pat<(atomic_load_azext_8 addr:$ptr), (LDBU addr:$ptr)>;
def : Pat<(atomic_load_sext_8 addr:$ptr), (LDBS addr:$ptr)>;
def : Pat<(atomic_load_azext_16 addr:$ptr), (LDHU addr:$ptr)>;
def : Pat<(atomic_load_sext_16 addr:$ptr), (LDHS addr:$ptr)>;
def : Pat<(atomic_store_8 GPR:$src, addr:$ptr), (STB GPR:$src, addr:$ptr)>;
def : Pat<(atomic_store_16 GPR:$src, addr:$ptr), (STH GPR:$src, addr:$ptr)>;
def : Pat<(atomic_store_32 GPR:$src, addr:$ptr), (STW GPR:$src, addr:$ptr)>;

def branchTarget : Operand<OtherVT>;
let isBranch = 1, isTerminator = 1 in {
  class CondBranch<string mnemonic> : DInst<(outs),
      (ins GPR:$lhs, GPR:$rhs, branchTarget:$target),
      mnemonic#" $lhs, $rhs, $target">;
  def BEQ : CondBranch<"BEQ">;
  def BNE : CondBranch<"BNE">;
  def BLTU : CondBranch<"BLTU">;
  def BGEU : CondBranch<"BGEU">;
  def BLTS : CondBranch<"BLTS">;
  def BGES : CondBranch<"BGES">;
  let isBarrier = 1 in
    def JMP : DInst<(outs), (ins branchTarget:$target), "JMP $target",
                    [(br bb:$target)]>;
  let isBarrier = 1, isIndirectBranch = 1, isPseudo = 1 in
    def JMPR : DInst<(outs), (ins GPR:$addr), "JALR ZERO, $addr, 0",
                     [(brind GPR:$addr)]>;
}

let isCall = 1, Defs = [L], Uses = [SP],
    hasSideEffects = 1, mayLoad = 1, mayStore = 1 in {
  def CALL : DInst<(outs), (ins i32imm:$callee), "CALL $callee">;
  let isPseudo = 1 in
    def CALLR : DInst<(outs), (ins GPR:$callee), "JALR L, $callee, 0">;
}
let isReturn = 1, isTerminator = 1, isBarrier = 1, Uses = [L], isPseudo = 1 in
  def RET : DInst<(outs), (ins), "RET">;
let hasSideEffects = 1, isTerminator = 1, isBarrier = 1 in
  def HALT : DInst<(outs), (ins), "HALT", [(trap)]>;
let hasSideEffects = 1, mayLoad = 1, mayStore = 1 in
  def FENCE : DInst<(outs), (ins), "FENCE">;
def NOP : DInst<(outs), (ins), "NOP">;
let isIndirectBranch = 1, isBranch = 1, hasSideEffects = 1 in
  def JALR : DInst<(outs GPR:$link), (ins GPR:$base, i32imm:$disp),
                   "JALR $link, $base, $disp">;
let mayLoad = 1, mayStore = 1, hasSideEffects = 1, Constraints = "$old = $expect" in
  def CAS : DInst<(outs GPR:$old), (ins GPR:$expect, GPR:$addr, GPR:$value),
                  "CAS $old, $addr, $value",
                  [(set GPR:$old, (atomic_cmp_swap_i32 GPR:$addr,
                                                      GPR:$expect, GPR:$value))]>;
let hasSideEffects = 1 in {
  def FENCEI : DInst<(outs), (ins), "FENCEI">;
  def SYS : DInst<(outs), (ins), "SYS">;
  def CSRR : DInst<(outs GPR:$dst), (ins i32imm:$csr), "CSRR $dst, $csr">;
  def CSRW : DInst<(outs), (ins i32imm:$csr, GPR:$src), "CSRW $csr, $src">;
  let isTerminator = 1, isBarrier = 1, isReturn = 1 in
    def ERET : DInst<(outs), (ins), "ERET">;
  def TLBI : DInst<(outs), (ins), "TLBI">;
  def WFI : DInst<(outs), (ins), "WFI">;
}

def DCallStart : SDNode<"ISD::CALLSEQ_START",
    SDCallSeqStart<[SDTCisVT<0,i32>, SDTCisVT<1,i32>]>,
    [SDNPHasChain, SDNPOutGlue]>;
def DCallEnd : SDNode<"ISD::CALLSEQ_END",
    SDCallSeqEnd<[SDTCisVT<0,i32>, SDTCisVT<1,i32>]>,
    [SDNPHasChain, SDNPOptInGlue, SDNPOutGlue]>;
let isPseudo = 1, Defs = [SP], Uses = [SP] in {
  def ADJCALLSTACKDOWN : DInst<(outs), (ins i32imm:$size, i32imm:$extra),
      "", [(DCallStart timm:$size, timm:$extra)]>;
  def ADJCALLSTACKUP : DInst<(outs), (ins i32imm:$size, i32imm:$extra),
      "", [(DCallEnd timm:$size, timm:$extra)]>;
}
