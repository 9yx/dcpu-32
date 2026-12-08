#include "DCPU32ISelLowering.h"
#include "DCPU32Subtarget.h"
#include "llvm/CodeGen/MachineFrameInfo.h"
#include "llvm/CodeGen/MachineRegisterInfo.h"
#include "llvm/IR/Instructions.h"
#include "llvm/Support/ErrorHandling.h"
#include "llvm/Support/MathExtras.h"
#include "llvm/Target/TargetMachine.h"
#include <array>

using namespace llvm;

namespace {
constexpr MCPhysReg ArgRegs[] = {DCPU32::A, DCPU32::B, DCPU32::C, DCPU32::X};

// The caller and callee see the same slot sequence, including holes. LLVM
// provides split scalars in target byte order with PartOffset set in bytes.
template <class Arg> unsigned takeSlot(unsigned &Next, const Arg &A) {
  if (A.VT != MVT::i32)
    report_fatal_error("DCPU32 ABI requires arguments legalized to words");
  if (A.Flags.isInAlloca() || A.Flags.isPreallocated() || A.Flags.isNest() ||
      A.Flags.isSwiftSelf() || A.Flags.isSwiftError() || A.Flags.isSwiftAsync())
    report_fatal_error("unsupported DCPU32 calling-convention attribute");
  if (A.PartOffset == 0 && !A.Flags.isByVal() &&
      (A.ArgVT == MVT::i64 || A.ArgVT == MVT::f64))
    Next = alignTo(Next, 2u);
  return Next++;
}

void checkCC(CallingConv::ID CC) {
  if (CC != CallingConv::C && CC != CallingConv::Fast &&
      CC != CallingConv::Cold)
    report_fatal_error("unsupported DCPU32 calling convention");
}

// Select one of two register values without control flow. Both operands
// have already been evaluated by the time they reach an ISD::SELECT.
SDValue selectWords(SDValue Cond, SDValue T, SDValue F, const SDLoc &DL,
                    SelectionDAG &DAG) {
  SDValue Mask = DAG.getNegative(Cond, DL, MVT::i32);
  SDValue Bits = DAG.getNode(ISD::XOR, DL, MVT::i32, T, F);
  return DAG.getNode(ISD::XOR, DL, MVT::i32, F,
                     DAG.getNode(ISD::AND, DL, MVT::i32, Bits, Mask));
}
} // namespace

DCPU32TargetLowering::DCPU32TargetLowering(const TargetMachine &TM,
                                           const DCPU32Subtarget &ST)
    : TargetLowering(TM, ST) {
  addRegisterClass(MVT::i32, &DCPU32::GPRRegClass);
  computeRegisterProperties(ST.getRegisterInfo());
  setStackPointerRegisterToSaveRestore(DCPU32::SP);
  setBooleanContents(ZeroOrOneBooleanContent);
  setMinFunctionAlignment(Align(4));
  setPrefFunctionAlignment(Align(4));
  setMinStackArgumentAlignment(Align(4));
  // Loading an absolute table entry costs more than a short branch tree.
  setMinimumJumpTableEntries(32);

  // Aligned RAM words are the largest native atomic unit. AtomicExpand uses a
  // masked word compare/exchange for smaller RMWs, preserving adjacent bytes.
  setMaxAtomicSizeInBitsSupported(32);
  setMinCmpXchgSizeInBits(32);
  setSupportsUnalignedAtomics(false);
  setOperationAction(ISD::ATOMIC_CMP_SWAP, MVT::i32, Legal);
  setOperationAction(ISD::ATOMIC_CMP_SWAP_WITH_SUCCESS, MVT::i32, Expand);

  for (unsigned Op :
       {ISD::SELECT, ISD::SELECT_CC, ISD::GlobalAddress, ISD::GlobalTLSAddress,
        ISD::ExternalSymbol, ISD::BlockAddress, ISD::ConstantPool,
        ISD::JumpTable, ISD::FRAMEADDR, ISD::RETURNADDR})
    setOperationAction(Op, MVT::i32, Custom);
  setOperationAction(ISD::BR_JT, MVT::Other, Expand);
  setOperationAction(ISD::VASTART, MVT::Other, Custom);
  for (unsigned Op :
       {ISD::VAARG, ISD::VACOPY, ISD::VAEND, ISD::STACKSAVE, ISD::STACKRESTORE})
    setOperationAction(Op, MVT::Other, Expand);
  for (unsigned Op :
       {ISD::SDIVREM,     ISD::UDIVREM,     ISD::SMUL_LOHI,
        ISD::UMUL_LOHI,   ISD::SHL_PARTS,   ISD::SRL_PARTS,
        ISD::SRA_PARTS,   ISD::ROTL,        ISD::ROTR,
        ISD::BSWAP,       ISD::CTTZ,        ISD::CTLZ,
        ISD::CTPOP,       ISD::BITREVERSE,  ISD::DYNAMIC_STACKALLOC,
        ISD::SMIN,        ISD::SMAX,        ISD::UMIN,
        ISD::UMAX,        ISD::ABS,         ISD::FSHL,
        ISD::FSHR,        ISD::UADDO,       ISD::USUBO,
        ISD::SADDO,       ISD::SSUBO,       ISD::UMULO,
        ISD::SMULO,       ISD::UADDO_CARRY, ISD::USUBO_CARRY,
        ISD::SADDO_CARRY, ISD::SSUBO_CARRY, ISD::ADDC,
        ISD::SUBC,        ISD::ADDE,        ISD::SUBE,
        ISD::UADDSAT,     ISD::SADDSAT,     ISD::USUBSAT,
        ISD::SSUBSAT,     ISD::USHLSAT,     ISD::SSHLSAT})
    setOperationAction(Op, MVT::i32, Expand);
  for (MVT VT : {MVT::i1, MVT::i8, MVT::i16})
    setOperationAction(ISD::SIGN_EXTEND_INREG, VT, Expand);
  for (ISD::LoadExtType Ext : {ISD::EXTLOAD, ISD::SEXTLOAD, ISD::ZEXTLOAD})
    setLoadExtAction(Ext, MVT::i32, MVT::i1, Promote);
}

EVT DCPU32TargetLowering::getSetCCResultType(const DataLayout &, LLVMContext &,
                                             EVT) const {
  return MVT::i32;
}

std::pair<unsigned, const TargetRegisterClass *>
DCPU32TargetLowering::getRegForInlineAsmConstraint(
    const TargetRegisterInfo *TRI, StringRef Constraint, MVT VT) const {
  if (Constraint == "r" && VT == MVT::i32)
    return {0u, &DCPU32::GPRRegClass};
  return TargetLowering::getRegForInlineAsmConstraint(TRI, Constraint, VT);
}

const char *DCPU32TargetLowering::getTargetNodeName(unsigned Opcode) const {
  switch (Opcode) {
  case DCPU32ISD::CALL:
    return "DCPU32ISD::CALL";
  case DCPU32ISD::RET_GLUE:
    return "DCPU32ISD::RET_GLUE";
  case DCPU32ISD::WRAPPER:
    return "DCPU32ISD::WRAPPER";
  default:
    return nullptr;
  }
}

SDValue DCPU32TargetLowering::LowerOperation(SDValue Op,
                                             SelectionDAG &DAG) const {
  SDLoc DL(Op);
  SDValue Sym;
  switch (Op.getOpcode()) {
  case ISD::GlobalTLSAddress:
    if (!DAG.getTarget().useEmulatedTLS())
      report_fatal_error("DCPU32 thread-local variables require emulated TLS",
                         /*GenCrashDiag=*/false);
    return LowerToTLSEmulatedModel(cast<GlobalAddressSDNode>(Op), DAG);
  case ISD::GlobalAddress: {
    auto *GA = cast<GlobalAddressSDNode>(Op);
    Sym = DAG.getTargetGlobalAddress(GA->getGlobal(), DL, MVT::i32,
                                     GA->getOffset());
    break;
  }
  case ISD::ExternalSymbol:
    Sym = DAG.getTargetExternalSymbol(
        cast<ExternalSymbolSDNode>(Op)->getSymbol(), MVT::i32);
    break;
  case ISD::ConstantPool: {
    auto *CP = cast<ConstantPoolSDNode>(Op);
    if (CP->isMachineConstantPoolEntry())
      Sym = DAG.getTargetConstantPool(CP->getMachineCPVal(), MVT::i32,
                                      CP->getAlign(), CP->getOffset());
    else
      Sym = DAG.getTargetConstantPool(CP->getConstVal(), MVT::i32,
                                      CP->getAlign(), CP->getOffset());
    break;
  }
  case ISD::JumpTable:
    Sym = DAG.getTargetJumpTable(cast<JumpTableSDNode>(Op)->getIndex(),
                                 MVT::i32);
    break;
  case ISD::BlockAddress: {
    auto *BA = cast<BlockAddressSDNode>(Op);
    Sym = DAG.getTargetBlockAddress(BA->getBlockAddress(), MVT::i32,
                                    BA->getOffset());
    break;
  }
  case ISD::SELECT_CC: {
    auto CC = cast<CondCodeSDNode>(Op.getOperand(4))->get();
    auto Cond =
        DAG.getSetCC(DL, MVT::i32, Op.getOperand(0), Op.getOperand(1), CC);
    return selectWords(Cond, Op.getOperand(2), Op.getOperand(3), DL, DAG);
  }
  case ISD::SELECT: {
    auto Bit = DAG.getZExtOrTrunc(Op.getOperand(0), DL, MVT::i32);
    auto Cond = DAG.getNode(ISD::AND, DL, MVT::i32, Bit,
                            DAG.getConstant(1, DL, MVT::i32));
    return selectWords(Cond, Op.getOperand(1), Op.getOperand(2), DL, DAG);
  }
  case ISD::FRAMEADDR:
  case ISD::RETURNADDR: {
    // The DCPU-32 ABI has no mandatory frame chain.
    if (Op.getConstantOperandVal(0) != 0)
      return DAG.getConstant(0, DL, MVT::i32);
    auto &MF = DAG.getMachineFunction();
    auto &Frame = MF.getFrameInfo();
    Register Reg;
    if (Op.getOpcode() == ISD::FRAMEADDR) {
      Frame.setFrameAddressIsTaken(true);
      Reg = MF.getSubtarget().getRegisterInfo()->getFrameRegister(MF);
    } else {
      Frame.setReturnAddressIsTaken(true);
      // Capture the incoming link, since a nested CALL redefines L.
      Reg = MF.addLiveIn(DCPU32::L, &DCPU32::GPRRegClass);
    }
    return DAG.getCopyFromReg(DAG.getEntryNode(), DL, Reg, MVT::i32);
  }
  case ISD::VASTART: {
    auto &MF = DAG.getMachineFunction();
    int FI = MF.getInfo<DCPU32MachineFunctionInfo>()->VarArgsFI;
    auto *Address = cast<SrcValueSDNode>(Op.getOperand(2))->getValue();
    return DAG.getStore(Op.getOperand(0), DL, DAG.getFrameIndex(FI, MVT::i32),
                        Op.getOperand(1), MachinePointerInfo(Address));
  }
  default:
    llvm_unreachable("unexpected DCPU32 custom operation");
  }
  return DAG.getNode(DCPU32ISD::WRAPPER, DL, MVT::i32, Sym);
}

SDValue DCPU32TargetLowering::LowerFormalArguments(
    SDValue Chain, CallingConv::ID CC, bool IsVarArg,
    const SmallVectorImpl<ISD::InputArg> &Ins, const SDLoc &DL,
    SelectionDAG &DAG, SmallVectorImpl<SDValue> &InVals) const {
  checkCC(CC);
  auto &MF = DAG.getMachineFunction();
  auto &Frame = MF.getFrameInfo();
  auto *Info = MF.getInfo<DCPU32MachineFunctionInfo>();
  std::array<SDValue, 4> IncomingRegs{};
  std::array<int, 4> Home{};
  auto registerValue = [&](unsigned Slot) {
    if (!IncomingRegs[Slot]) {
      Register V = MF.addLiveIn(ArgRegs[Slot], &DCPU32::GPRRegClass);
      IncomingRegs[Slot] =
          DAG.getCopyFromReg(DAG.getEntryNode(), DL, V, MVT::i32);
    }
    return IncomingRegs[Slot];
  };

  if (IsVarArg) {
    for (unsigned Slot = 0; Slot < 4; ++Slot) {
      Home[Slot] = Frame.CreateFixedObject(4, 4 * Slot, false);
      Chain = DAG.getStore(Chain, DL, registerValue(Slot),
                           DAG.getFrameIndex(Home[Slot], MVT::i32),
                           MachinePointerInfo::getFixedStack(MF, Home[Slot]));
    }
  }
  unsigned Next = 0;
  for (const auto &In : Ins) {
    unsigned Slot = takeSlot(Next, In);
    SDValue V;
    if (Slot < 4) {
      V = registerValue(Slot);
    } else {
      int FI = Frame.CreateFixedObject(4, 4 * Slot, true);
      V = DAG.getLoad(MVT::i32, DL, Chain, DAG.getFrameIndex(FI, MVT::i32),
                      MachinePointerInfo::getFixedStack(MF, FI));
      Chain = V.getValue(1);
    }
    if (In.Flags.isSRet()) {
      Info->StructResult =
          MF.getRegInfo().createVirtualRegister(&DCPU32::GPRRegClass);
      Chain = DAG.getCopyToReg(Chain, DL, Info->StructResult, V);
    }
    InVals.push_back(V);
  }
  if (IsVarArg)
    Info->VarArgsFI =
        Next < 4 ? Home[Next] : Frame.CreateFixedObject(4, 4 * Next, true);
  return Chain;
}

SDValue
DCPU32TargetLowering::LowerCall(CallLoweringInfo &CLI,
                                SmallVectorImpl<SDValue> &InVals) const {
  checkCC(CLI.CallConv);
  if (CLI.CB && CLI.CB->isMustTailCall())
    report_fatal_error("DCPU32 does not support musttail");
  CLI.IsTailCall = false;
  auto &DAG = CLI.DAG;
  auto &MF = DAG.getMachineFunction();
  auto &Frame = MF.getFrameInfo();
  const auto &DL = CLI.DL;
  SDValue Chain = CLI.Chain;
  SmallVector<std::pair<unsigned, SDValue>, 8> Args;
  unsigned Next = 0;
  for (unsigned I = 0; I < CLI.Outs.size(); ++I) {
    auto &Out = CLI.Outs[I];
    unsigned Slot = takeSlot(Next, Out);
    SDValue V = CLI.OutVals[I];
    if (Out.Flags.isByVal()) {
      // Preserve the source even when the callee mutates its by-value object.
      auto Size = Out.Flags.getByValSize();
      Align Alignment = Out.Flags.getNonZeroByValAlign();
      int FI = Frame.CreateStackObject(std::max(1u, Size), Alignment, false);
      auto Copy = DAG.getFrameIndex(FI, MVT::i32);
      if (Size)
        Chain = DAG.getMemcpy(
            Chain, DL, Copy, V, DAG.getIntPtrConstant(Size, DL), Alignment,
            Alignment, false, true, nullptr, std::nullopt,
            MachinePointerInfo::getFixedStack(MF, FI), MachinePointerInfo());
      V = Copy;
    }
    Args.emplace_back(Slot, V);
  }

  uint64_t Bytes = alignTo(std::max(Next, 4u) * uint64_t(4), 16u);
  Frame.setHasCalls(true);
  Frame.setMaxCallFrameSize(std::max(Frame.getMaxCallFrameSize(), Bytes));
  Chain = DAG.getCALLSEQ_START(Chain, Bytes, 0, DL);
  SDValue SP;
  for (auto [Slot, V] : Args) {
    if (Slot < 4)
      continue;
    if (!SP) {
      SP = DAG.getCopyFromReg(Chain, DL, DCPU32::SP, MVT::i32);
      Chain = SP.getValue(1);
    }
    unsigned Offset = 4 * Slot;
    auto Addr = DAG.getMemBasePlusOffset(SP, TypeSize::getFixed(Offset), DL);
    Chain = DAG.getStore(Chain, DL, V, Addr,
                         MachinePointerInfo::getStack(MF, Offset));
  }

  auto Callee = CLI.Callee;
  if (auto *G = dyn_cast<GlobalAddressSDNode>(Callee))
    Callee = DAG.getTargetGlobalAddress(G->getGlobal(), DL, MVT::i32,
                                        G->getOffset());
  else if (auto *E = dyn_cast<ExternalSymbolSDNode>(Callee))
    Callee = DAG.getTargetExternalSymbol(E->getSymbol(), MVT::i32);
  // Shared objects can map outside the direct CALL displacement range.
  if (DAG.getTarget().getCodeModel() == CodeModel::Large &&
      (Callee.getOpcode() == ISD::TargetGlobalAddress ||
       Callee.getOpcode() == ISD::TargetExternalSymbol))
    Callee = DAG.getNode(DCPU32ISD::WRAPPER, DL, MVT::i32, Callee);

  SDValue Glue;
  SmallVector<SDValue, 8> Ops{Chain, Callee};
  for (auto [Slot, V] : Args) {
    if (Slot >= 4)
      break;
    auto Reg = ArgRegs[Slot];
    Chain = DAG.getCopyToReg(Chain, DL, Reg, V, Glue);
    Glue = Chain.getValue(1);
    Ops.push_back(DAG.getRegister(Reg, MVT::i32));
  }
  Ops[0] = Chain;
  const auto *TRI = MF.getSubtarget().getRegisterInfo();
  Ops.push_back(
      DAG.getRegisterMask(TRI->getCallPreservedMask(MF, CLI.CallConv)));
  if (Glue)
    Ops.push_back(Glue);
  Chain = DAG.getNode(DCPU32ISD::CALL, DL, DAG.getVTList(MVT::Other, MVT::Glue),
                      Ops);
  Chain = DAG.getCALLSEQ_END(Chain, Bytes, 0, Chain.getValue(1), DL);
  Glue = Chain.getValue(1);
  if (CLI.Ins.size() > 2)
    report_fatal_error("DCPU32 larger return requires sret");
  for (unsigned I = 0; I < CLI.Ins.size(); ++I) {
    auto V = DAG.getCopyFromReg(Chain, DL, ArgRegs[I], MVT::i32, Glue);
    Chain = V.getValue(1);
    Glue = V.getValue(2);
    InVals.push_back(V);
  }
  return Chain;
}

bool DCPU32TargetLowering::CanLowerReturn(
    CallingConv::ID, MachineFunction &, bool,
    const SmallVectorImpl<ISD::OutputArg> &Outs, LLVMContext &,
    const Type *RetTy) const {
  return Outs.size() <= 2 && (!RetTy || !RetTy->isAggregateType());
}

SDValue
DCPU32TargetLowering::LowerReturn(SDValue Chain, CallingConv::ID CC, bool,
                                  const SmallVectorImpl<ISD::OutputArg> &Outs,
                                  const SmallVectorImpl<SDValue> &OutVals,
                                  const SDLoc &DL, SelectionDAG &DAG) const {
  checkCC(CC);
  auto &MF = DAG.getMachineFunction();
  Register SRet = MF.getInfo<DCPU32MachineFunctionInfo>()->StructResult;
  SmallVector<SDValue, 2> Words(OutVals.begin(), OutVals.end());
  if (SRet) {
    if (!Words.empty())
      report_fatal_error("DCPU32 sret must return void");
    auto Ptr = DAG.getCopyFromReg(Chain, DL, SRet, MVT::i32);
    Chain = Ptr.getValue(1);
    Words.push_back(Ptr);
  }
  if (Words.size() > 2)
    report_fatal_error("DCPU32 larger return requires sret");
  SDValue Glue;
  SmallVector<SDValue, 4> Ops{Chain};
  for (unsigned I = 0; I < Words.size(); ++I) {
    Chain = DAG.getCopyToReg(Chain, DL, ArgRegs[I], Words[I], Glue);
    Glue = Chain.getValue(1);
    Ops.push_back(DAG.getRegister(ArgRegs[I], MVT::i32));
  }
  Ops[0] = Chain;
  if (Glue)
    Ops.push_back(Glue);
  return DAG.getNode(DCPU32ISD::RET_GLUE, DL, MVT::Other, Ops);
}
