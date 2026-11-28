#pragma once
#include "DCPU32.h"
#include "DCPU32FrameLowering.h"
#include "DCPU32ISelLowering.h"
#include "DCPU32InstrInfo.h"
#include "llvm/CodeGen/SelectionDAGTargetInfo.h"
#define GET_SUBTARGETINFO_HEADER
#include "DCPU32GenSubtargetInfo.inc"

namespace llvm {
class DCPU32Subtarget final : public DCPU32GenSubtargetInfo {
  DCPU32InstrInfo Instructions;
  DCPU32FrameLowering Frames;
  DCPU32TargetLowering Lowering;
  SelectionDAGTargetInfo DAGInfo;

public:
  DCPU32Subtarget(const Triple &, StringRef, StringRef, const TargetMachine &);
  void initLibcallLoweringInfo(LibcallLoweringInfo &) const override;
  void ParseSubtargetFeatures(StringRef, StringRef, StringRef);
  const SelectionDAGTargetInfo *getSelectionDAGInfo() const override {
    return &DAGInfo;
  }
  const DCPU32InstrInfo *getInstrInfo() const override { return &Instructions; }
  const DCPU32RegisterInfo *getRegisterInfo() const override {
    return &Instructions.getRegisterInfo();
  }
  const DCPU32FrameLowering *getFrameLowering() const override {
    return &Frames;
  }
  const DCPU32TargetLowering *getTargetLowering() const override {
    return &Lowering;
  }
};
} // namespace llvm
