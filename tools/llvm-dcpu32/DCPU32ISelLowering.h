#ifndef LLVM_LIB_TARGET_DCPU32_ISELLOWERING_H
#define LLVM_LIB_TARGET_DCPU32_ISELLOWERING_H

#include "llvm/CodeGen/MachineFunction.h"
#include "llvm/CodeGen/TargetLowering.h"

namespace llvm {
class DCPU32Subtarget;

namespace DCPU32ISD {
enum NodeType : unsigned {
  FIRST_NUMBER = ISD::BUILTIN_OP_END,
  CALL,
  RET_GLUE,
  WRAPPER
};
}

struct DCPU32MachineFunctionInfo final : MachineFunctionInfo {
  Register StructResult;
  int VarArgsFI = 0;
  DCPU32MachineFunctionInfo(const Function &, const TargetSubtargetInfo *) {}
  MachineFunctionInfo *
  clone(BumpPtrAllocator &Allocator, MachineFunction &,
        const DenseMap<MachineBasicBlock *, MachineBasicBlock *> &)
      const override {
    return MachineFunctionInfo::create(Allocator, *this);
  }
};

class DCPU32TargetLowering final : public TargetLowering {
public:
  DCPU32TargetLowering(const TargetMachine &, const DCPU32Subtarget &);
  EVT getSetCCResultType(const DataLayout &, LLVMContext &, EVT) const override;
  AtomicExpansionKind
  shouldExpandAtomicRMWInIR(const AtomicRMWInst *) const override {
    return AtomicExpansionKind::CmpXChg;
  }
  bool shouldInsertFencesForAtomic(const Instruction *) const override {
    return true;
  }
  bool areJTsAllowed(const Function *) const override { return false; }
  std::pair<unsigned, const TargetRegisterClass *>
  getRegForInlineAsmConstraint(const TargetRegisterInfo *, StringRef,
                               MVT) const override;
  const char *getTargetNodeName(unsigned Opcode) const override;
  SDValue LowerOperation(SDValue Op, SelectionDAG &DAG) const override;
  SDValue LowerFormalArguments(SDValue Chain, CallingConv::ID CC, bool IsVarArg,
                               const SmallVectorImpl<ISD::InputArg> &Ins,
                               const SDLoc &DL, SelectionDAG &DAG,
                               SmallVectorImpl<SDValue> &InVals) const override;
  SDValue LowerCall(CallLoweringInfo &CLI,
                    SmallVectorImpl<SDValue> &InVals) const override;
  bool CanLowerReturn(CallingConv::ID, MachineFunction &, bool,
                      const SmallVectorImpl<ISD::OutputArg> &, LLVMContext &,
                      const Type *) const override;
  SDValue LowerReturn(SDValue Chain, CallingConv::ID CC, bool IsVarArg,
                      const SmallVectorImpl<ISD::OutputArg> &Outs,
                      const SmallVectorImpl<SDValue> &OutVals, const SDLoc &DL,
                      SelectionDAG &DAG) const override;
};
} // namespace llvm
#endif
