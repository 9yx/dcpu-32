#pragma once
#include "DCPU32Subtarget.h"
#include "llvm/CodeGen/CodeGenTargetMachineImpl.h"
#include "llvm/Target/TargetLoweringObjectFile.h"

namespace llvm {
class DCPU32TargetMachine final : public CodeGenTargetMachineImpl {
  std::unique_ptr<TargetLoweringObjectFile> ObjectFile;
  DCPU32Subtarget Subtarget;

public:
  DCPU32TargetMachine(const Target &, const Triple &, StringRef, StringRef,
                      const TargetOptions &, std::optional<Reloc::Model>,
                      std::optional<CodeModel::Model>, CodeGenOptLevel, bool);
  const DCPU32Subtarget *getSubtargetImpl(const Function &) const override {
    return &Subtarget;
  }
  TargetLoweringObjectFile *getObjFileLowering() const override {
    return ObjectFile.get();
  }
  TargetPassConfig *createPassConfig(PassManagerBase &) override;
  MachineFunctionInfo *
  createMachineFunctionInfo(BumpPtrAllocator &A, const Function &F,
                            const TargetSubtargetInfo *STI) const override {
    return MachineFunctionInfo::create<DCPU32MachineFunctionInfo>(A, F, STI);
  }
};
} // namespace llvm
